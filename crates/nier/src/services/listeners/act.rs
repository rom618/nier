//! The commands listeners run at a signal: one at a time for each, told of their signals in a private file.
use super::{COMMAND_TIMEOUT, TICK, processes, watch};
use crate::AppState;
use crate::db::listeners::act::{self as q, Given, Ran};
use crate::db::listeners::{self as lq, ListenerRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::platform::group::{self, Group};
use crate::platform::shell;
use crate::platform::temp_file::TempFile;
use crate::services::redact;
use crate::util::sync::lock;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::AbortHandle;
use crate::util::said::shown;

const RESULT_CHARS: usize = 2_000;

#[derive(Default)]
pub struct State {
    running: Mutex<HashMap<i64, AbortHandle>>,
    /// The last signal a hold kept: all up to it go in one run.
    kept: Mutex<HashMap<i64, i64>>,
}

/// One run at a time for a listener, until this is dropped.
struct Turn {
    state: AppState,
    id: i64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&self.state.listeners.act.running).remove(&self.id);
    }
}

/// Starts the commands that can run now, without waiting for them.
pub async fn tick(state: &AppState, _now: i64) -> ServiceResult<()> {
    for id in q::ready(&state.pool).await? {
        start(state, id).await?;
    }
    Ok(())
}

async fn start(state: &AppState, id: i64) -> ServiceResult<()> {
    let Some(listener) = lq::get(&state.pool, id).await? else { return Ok(()) };
    let Some(folder) = watch::folder_to_check_in(state, &listener).await? else { return Ok(()) };
    // Held over the spawn: the run takes itself out only once it is in.
    let mut running = lock(&state.listeners.act.running);
    if running.contains_key(&id) {
        return Ok(());
    }
    let turn = Turn { state: state.clone(), id };
    let task = tokio::spawn(async move {
        let ran = run(&turn.state, &listener, &folder).await;
        let state = turn.state.clone();
        drop(turn);
        match ran {
            Ok(()) => state.listeners.notify.notify_one(),
            // No tick of its own: what cannot be written would be tried again at once, for ever.
            Err(e) => tracing::warn!(listener = id, error = %e, "the command of a listener was not run"),
        }
    });
    running.insert(id, task.abort_handle());
    Ok(())
}

async fn run(state: &AppState, listener: &ListenerRow, folder: &Path) -> ServiceResult<()> {
    let kept = lock(&state.listeners.act.kept).remove(&listener.id).unwrap_or(0);
    let signals = match q::claim(&state.pool, listener.id, kept).await {
        Ok(signals) => signals,
        Err(e) => {
            if kept > 0 {
                lock(&state.listeners.act.kept).entry(listener.id).or_insert(kept);
            }
            return Err(e.into());
        }
    };
    if signals.is_empty() {
        return Ok(());
    }
    super::publish(state, listener.thread_id).await?;
    let ids: Vec<i64> = signals.iter().map(|s| s.id).collect();
    let mut ran = command(state, &listener.effect_text, folder, &signals).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    ran.result = redact::redact("user_text", &ran.result, &redact::live_paths(state).await).0;
    // The command has run: its end is written when the database takes it, and no other run starts meanwhile.
    while let Err(e) = q::finish(&state.pool, listener.id, &ids, &ran, now_ms()).await {
        tracing::warn!(listener = listener.id, error = %e, "the end of a listener's command was not written");
        tokio::time::sleep(TICK).await;
    }
    super::publish(state, listener.thread_id).await
}

async fn command(state: &AppState, text: &str, folder: &Path, signals: &[Given]) -> serde_json::Result<Ran> {
    let list = serde_json::to_vec(signals)?;
    let output = Mutex::new(Vec::new());
    let ended = ended(state, text, folder, &list, &output).await;
    let output = shell::said(&lock(&output));
    let said = output.trim_end();
    let said = &said[said.char_indices().rev().nth(RESULT_CHARS - 1).map_or(0, |(at, _)| at)..];
    Ok(match ended {
        Ok(status) => Ran { state: if status.success() { "done" } else { "failed" }, exit_code: status.code(), result: said.into() },
        Err(why) => Ran { state: "failed", exit_code: None, result: format!("{said}\n{why}").trim_start().into() },
    })
}

/// Keeps the last bytes of what a stream says, in `into`.
async fn keep(mut stream: impl AsyncRead + Unpin, into: &Mutex<Vec<u8>>) -> io::Result<()> {
    let mut piece = [0; 8192];
    loop {
        let read = stream.read(&mut piece).await?;
        if read == 0 {
            return Ok(());
        }
        let mut kept = lock(into);
        kept.extend_from_slice(&piece[..read]);
        let over = kept.len().saturating_sub(RESULT_CHARS * 4);
        kept.drain(..over);
    }
}

/// Runs the command with the signals in the file `NIER_SIGNAL_FILE` names: nothing received is ever in the command itself.
async fn ended(state: &AppState, text: &str, folder: &Path, signals: &[u8], output: &Mutex<Vec<u8>>) -> Result<ExitStatus, String> {
    let cannot = |e: io::Error| format!("cannot start: {e}");
    // Before the shell writes its script.
    if !folder.is_dir() {
        return Err(shown!("cannot start: the topic's folder is missing").into());
    }
    let files = processes::files_dir(state);
    let file = TempFile::new(&files, "signal", "json", signals).map_err(cannot)?;
    let (mut command, _script) = shell::line(text, &files).map_err(cannot)?;
    command.current_dir(folder).env("NIER_SIGNAL_FILE", file.path()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    group::lead(&mut command);
    let mut child = command.spawn().map_err(cannot)?;
    let helpers = Group::of(&child).map_err(cannot)?;
    let noted = processes::note(state, &child).await;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else { return Err("cannot read the command".into()) };
    let ran = async { tokio::try_join!(keep(out, output), keep(err, output), child.wait()) };
    let (_, _, status) = tokio::time::timeout(COMMAND_TIMEOUT, ran).await.map_err(|_| format!("stopped after {} min", COMMAND_TIMEOUT.as_secs() / 60))?.map_err(|e| e.to_string())?;
    helpers.ended();
    processes::over(state, noted).await;
    Ok(status)
}

/// Called before a hold ends: what it kept goes in one run.
pub async fn resumed(state: &AppState, listener_id: i64) -> ServiceResult<()> {
    if let Some(last) = q::last_waiting(&state.pool, listener_id).await? {
        lock(&state.listeners.act.kept).insert(listener_id, last);
    }
    Ok(())
}

/// Stops the command a removed listener is running.
pub fn stop(state: &AppState, listener_id: i64) {
    lock(&state.listeners.act.kept).remove(&listener_id);
    if let Some(run) = lock(&state.listeners.act.running).get(&listener_id) {
        run.abort();
    }
}
