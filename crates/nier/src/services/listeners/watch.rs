//! Files and commands, checked at their interval: a signal when what is seen changes.
use super::{BODY_KEPT_CHARS, CHECK_TIMEOUT, CHECKS_AT_ONCE, FAILS_BEFORE_FAILING, NewSignal, processes, size_text};
use crate::AppState;
use crate::db::listeners::{self as q, ListenerRow, watch as wq};
use crate::db::{now_ms, topics as tq};
use crate::error::{ServiceError, ServiceResult};
use crate::platform::group::{self, Group};
use crate::platform::shell;
use crate::services::{auth, item_alarm, redact, topic_files};
use crate::util::sync::lock;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::Semaphore;
use crate::util::said::shown;

/// What is seen of a file that is not there.
const GONE: &str = "absent";
const ERROR_CHARS: usize = 2_000;
const MINUTE_MS: i64 = 60_000;
const LONGEST_WAIT_MS: i64 = 60 * MINUTE_MS;

pub struct State {
    checking: Mutex<HashSet<i64>>,
    places: Semaphore,
    /// A changed file that must be the same at the next check: its path and stamp.
    changing: Mutex<HashMap<i64, (String, String)>>,
}

impl Default for State {
    fn default() -> Self {
        Self { checking: Mutex::default(), places: Semaphore::new(CHECKS_AT_ONCE), changing: Mutex::default() }
    }
}

/// One check at a time for a listener, until this is dropped.
struct Claim {
    state: AppState,
    id: i64,
}

impl Drop for Claim {
    fn drop(&mut self) {
        lock(&self.state.listeners.watch.checking).remove(&self.id);
    }
}

fn claim(state: &AppState, id: i64) -> Option<Claim> {
    lock(&state.listeners.watch.checking).insert(id).then(|| Claim { state: state.clone(), id })
}

/// What a good check found.
#[derive(Default)]
struct Found {
    /// What is seen now; none keeps what was.
    seen: Option<String>,
    signal: Option<NewSignal>,
}

/// Starts the checks that are due, without waiting for them.
pub async fn tick(state: &AppState, now: i64) -> ServiceResult<()> {
    for id in wq::due(&state.pool, now).await? {
        if let Some(claim) = claim(state, id) {
            tokio::spawn(async move {
                if let Err(e) = check(&claim).await {
                    tracing::warn!(listener = claim.id, error = %e, "a listened file or command was not checked");
                }
            });
        }
    }
    Ok(())
}

pub async fn check_now(state: &AppState, listener: &ListenerRow) -> ServiceResult<()> {
    if folder_to_check_in(state, listener).await?.is_none() {
        return Err(ServiceError::Conflict(shown!("nothing is checked while its topic or conversation is paused or closed").into()));
    }
    let claim = claim(state, listener.id).ok_or_else(|| ServiceError::Conflict(shown!("this listener is being checked").into()))?;
    tokio::spawn(async move { check(&claim).await }).await.map_err(|e| ServiceError::Internal(e.to_string()))?
}

/// The topic's folder; none when nothing of this listener may run.
pub(super) async fn folder_to_check_in(state: &AppState, row: &ListenerRow) -> ServiceResult<Option<PathBuf>> {
    let Some(thread) = tq::get_thread(&state.pool, row.thread_id).await? else { return Ok(None) };
    if thread.state == "paused" || item_alarm::target_thread(state, thread.topic_id, Some(thread.id)).await?.is_none() {
        return Ok(None);
    }
    Ok(tq::get_topic(&state.pool, thread.topic_id).await?.map(|topic| topic_files::folder_of(&state.config, &topic)))
}

async fn check(claim: &Claim) -> ServiceResult<()> {
    let state = &claim.state;
    let _place = state.listeners.watch.places.acquire().await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let Some(row) = q::get(&state.pool, claim.id).await? else { return Ok(()) };
    let (None, Some(target)) = (&row.off_by, row.target.as_deref()) else { return Ok(()) };
    let Some(folder) = folder_to_check_in(state, &row).await? else { return Ok(()) };
    let at = now_ms();
    let found = if row.source == "command" { command(state, &row, target, &folder).await } else { file(state, &row, target).await };
    // The rule may have changed while this ran.
    let Some(now) = q::get(&state.pool, row.id).await? else { return Ok(()) };
    if now.off_by.is_some() || (&now.source, &now.target, now.every_min) != (&row.source, &row.target, row.every_min) {
        return Ok(());
    }
    match found {
        Ok(found) => {
            if let Some(signal) = found.signal {
                super::record(state, &now, signal).await?;
            }
            wq::good(&state.pool, row.id, target, found.seen.as_deref(), at, at + wait_ms(row.every_min, 0)).await?;
        }
        Err(why) => {
            let why = redact::redact("user_text", &why, &redact::live_paths(state).await).0;
            wq::failed(&state.pool, row.id, target, &why, at, at + wait_ms(row.every_min, now.fails + 1)).await?;
        }
    }
    super::publish(state, row.thread_id).await
}

/// The time to the next check: a file every minute; doubled at each failure once failing, up to an hour.
fn wait_ms(every_min: Option<i64>, fails: i64) -> i64 {
    let every = every_min.unwrap_or(1) * MINUTE_MS;
    if fails < FAILS_BEFORE_FAILING {
        return every;
    }
    (every << (fails - FAILS_BEFORE_FAILING + 1).min(6)).min(LONGEST_WAIT_MS)
}

fn too_long() -> String {
    format!("stopped after {} s", CHECK_TIMEOUT.as_secs())
}

async fn command(state: &AppState, row: &ListenerRow, text: &str, folder: &Path) -> Result<Found, String> {
    let output = run(state, text, folder).await?;
    let stamp = auth::hash(&output);
    let Some(seen) = &row.seen else { return Ok(Found { seen: Some(stamp), signal: None }) };
    if output.is_empty() || *seen == stamp {
        return Ok(Found::default());
    }
    let signal = NewSignal { summary: shown!("answered").into(), body: Some(output), delivery: None };
    Ok(Found { seen: Some(stamp), signal: Some(signal) })
}

/// The first `max` bytes of a stream, which is read to its end.
async fn head(mut stream: impl AsyncRead + Unpin, max: usize) -> io::Result<Vec<u8>> {
    let (mut kept, mut piece) = (Vec::new(), [0; 8192]);
    loop {
        let read = stream.read(&mut piece).await?;
        if read == 0 {
            return Ok(kept);
        }
        kept.extend_from_slice(&piece[..read.min(max - kept.len())]);
    }
}

/// The last `max` bytes of a stream.
async fn tail(mut stream: impl AsyncRead + Unpin, max: usize) -> io::Result<Vec<u8>> {
    let (mut kept, mut piece) = (Vec::new(), [0; 8192]);
    loop {
        let read = stream.read(&mut piece).await?;
        if read == 0 {
            return Ok(kept);
        }
        kept.extend_from_slice(&piece[..read]);
        kept.drain(..kept.len().saturating_sub(max));
    }
}

/// What a check reads from a command: its trimmed output, nothing when it fails without a word.
async fn run(state: &AppState, text: &str, folder: &Path) -> Result<String, String> {
    let cannot = |e: io::Error| format!("cannot start: {e}");
    // Before the shell writes its script.
    if !folder.is_dir() {
        return Err(shown!("cannot start: the topic's folder is missing").into());
    }
    let (mut command, _script) = shell::line(text, &processes::files_dir(state)).map_err(cannot)?;
    command.current_dir(folder).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    group::lead(&mut command);
    let mut child = command.spawn().map_err(cannot)?;
    let helpers = Group::of(&child).map_err(cannot)?;
    let noted = processes::note(state, &child).await;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else { return Err("cannot read the command".into()) };
    // One character more than is kept, so that the cut is said.
    let ran = async { tokio::try_join!(head(out, (BODY_KEPT_CHARS + 1) * 4), tail(err, ERROR_CHARS * 4), child.wait()) };
    let (out, err, status) = tokio::time::timeout(CHECK_TIMEOUT, ran).await.map_err(|_| too_long())?.map_err(|e| e.to_string())?;
    helpers.ended();
    processes::over(state, noted).await;
    if status.success() {
        return Ok(shell::said(&out).trim().chars().take(BODY_KEPT_CHARS + 1).collect());
    }
    let err = shell::said(&err);
    let err = err.trim();
    let said = &err[err.char_indices().rev().nth(ERROR_CHARS - 1).map_or(0, |(at, _)| at)..];
    match status.code() {
        Some(_) if said.is_empty() => Ok(String::new()),
        Some(code) => Err(format!("exit {code}: {said}")),
        None => Err(format!("the command was killed: {said}")),
    }
}

/// A changed file is a signal once two checks in a row see it the same: one being written is not.
async fn file(state: &AppState, row: &ListenerRow, path: &str) -> Result<Found, String> {
    let meta = match tokio::time::timeout(CHECK_TIMEOUT, tokio::fs::metadata(path)).await.map_err(|_| too_long())? {
        Ok(meta) if meta.is_dir() => return Err(shown!("is a folder, not a file").into()),
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            lock(&state.listeners.watch.changing).remove(&row.id);
            return Ok(Found { seen: Some(GONE.into()), signal: None });
        }
        Err(e) => return Err(e.to_string()),
    };
    let modified = meta.modified().map_err(|e| e.to_string())?.duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?;
    let stamp = format!("{}:{}", meta.len(), modified.as_nanos());
    let mut changing = lock(&state.listeners.watch.changing);
    let now = (path.to_string(), stamp.clone());
    match &row.seen {
        Some(seen) if *seen != stamp => {
            if changing.get(&row.id) != Some(&now) {
                changing.insert(row.id, now);
                return Ok(Found::default());
            }
            changing.remove(&row.id);
            let signal = NewSignal { summary: size_text(meta.len()), body: None, delivery: None };
            Ok(Found { seen: Some(stamp), signal: Some(signal) })
        }
        first_or_same => {
            changing.remove(&row.id);
            Ok(Found { seen: first_or_same.is_none().then_some(stamp), signal: None })
        }
    }
}
