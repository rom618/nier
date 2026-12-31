//! The one rules repository plugged into this Nier: read, followed, and the last text read kept.

use axum::http::StatusCode;

use crate::AppState;
use crate::db::rules_repo::{self as q, RepoRow};
use crate::db::workers as workers_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::rules_repo::{self, Read, Repo};
use crate::services::stream::StreamMsg;
use crate::util::net;
use crate::util::said::{Said, said, shown};
use crate::util::time::now_ms;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

const DAY_MS: i64 = 24 * 3600 * 1000;
const LOOK: Duration = Duration::from_secs(3600);
const UNREADABLE: &str = "What was kept of it cannot be read: it is to be read again within the hour";
/// One git read at a time, held until what it read is kept: they share the store and the written texts.
static FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What is kept of the last read that passed the checks.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    repo: Repo,
    /// When the text of a rule was last seen to change, by rule id.
    changed: BTreeMap<String, i64>,
}

pub struct Plugged {
    pub address: String,
    pub repo: Repo,
    pub changed: BTreeMap<String, i64>,
    pub read_at: Option<i64>,
    /// Why what it holds now is not what is sent.
    pub error: Option<String>,
    /// Set by `NIER_RULES_REPO`: not changed from the screen.
    pub set_by_config: bool,
}

/// Where a git repository is fetched and its listed files written.
fn home(state: &AppState) -> PathBuf {
    state.config.db_path.parent().unwrap_or(std::path::Path::new(".")).join("rules-repo")
}

/// A full path is a folder even once `nier.json` or the folder itself is gone, unless it is a bare git repository.
fn is_folder(address: &str) -> bool {
    let path = rules_repo::expand(address);
    let bare = path.join("HEAD").is_file() && path.join("objects").is_dir();
    path.join(rules_repo::MANIFEST).is_file() || (path.is_absolute() && !bare)
}

async fn turn(address: &str) -> Option<tokio::sync::MutexGuard<'static, ()>> {
    if is_folder(address) { None } else { Some(FETCH.lock().await) }
}

/// A rules text beside the repository would be a second source that may contradict it.
fn beside(state: &AppState) -> Option<Said> {
    let file = state.config.worker_append_prompt_file.as_ref()?;
    Some(said!("Nier already adds the text of {file} (NIER_WORKER_APPEND_PROMPT_FILE). Move it into a file of the repository, list it in {manifest}, then remove the setting.", file = file.display().to_string(), manifest = rules_repo::MANIFEST))
}

async fn read(state: &AppState, address: &str) -> Result<Read, Vec<String>> {
    if is_folder(address) {
        return rules_repo::read_folder(&rules_repo::expand(address));
    }
    let path = rules_repo::expand(address);
    let address = if path.is_dir() { path.to_string_lossy().into_owned() } else { address.to_string() };
    rules_repo::read_address(&address, &home(state)).await
}

/// `None` when nothing is kept of this address.
fn kept(row: Option<&RepoRow>, address: &str) -> Option<Result<Kept, serde_json::Error>> {
    row.filter(|r| r.address == address).and_then(|r| r.content.as_deref()).map(serde_json::from_str)
}

fn newer(before: Option<Kept>, repo: Repo, now: i64) -> Kept {
    let Some(before) = before else { return Kept { repo, changed: BTreeMap::new() } };
    let mut changed = before.changed;
    for rule in &repo.rules {
        if before.repo.rules.iter().find(|r| r.id == rule.id).is_none_or(|r| r.text != rule.text) {
            changed.insert(rule.id.clone(), now);
        }
    }
    Kept { repo, changed }
}

/// Keeps what was read; a read that failed leaves the last text in place and says why.
/// Without `plugging`, nothing is written once another address, or none, is plugged in.
async fn record(state: &AppState, address: &str, result: Result<Read, Vec<String>>, plugging: bool) -> ServiceResult<RepoRow> {
    let row = q::get(&state.pool).await?;
    let before = kept(row.as_ref(), address).and_then(Result::ok);
    let held = row.as_ref().filter(|r| r.address == address).map(|r| (r.content.clone(), r.error.clone()));
    let now = now_ms();
    let next = match result {
        Ok(read) => {
            let content = serde_json::to_string(&newer(before, read.repo, now)).map_err(|e| ServiceError::Internal(e.to_string()))?;
            RepoRow { address: address.into(), content: Some(content), read_at: Some(now), error: None }
        }
        Err(problems) => {
            let last = row.filter(|r| r.address == address);
            RepoRow { address: address.into(), content: last.as_ref().and_then(|r| r.content.clone()), read_at: last.and_then(|r| r.read_at), error: Some(problems.join("; ")) }
        }
    };
    if plugging || state.config.rules_repo.is_some() {
        q::put(&state.pool, &next).await?;
    } else {
        q::update(&state.pool, &next).await?;
    }
    // The screen itself reads a folder: told of a read that changed nothing, it would ask again without end.
    if !is_folder(address) || held != Some((next.content.clone(), next.error.clone())) {
        state.bus.send(StreamMsg::Rules);
    }
    Ok(next)
}

async fn address(state: &AppState) -> ServiceResult<Option<(String, bool)>> {
    let found = match &state.config.rules_repo {
        Some(address) => Some((address.clone(), true)),
        None => q::get(&state.pool).await?.map(|row| (row.address, false)),
    };
    // One kept before such an address was refused is neither used nor shown.
    Ok(found.filter(|(address, _)| !net::holds_secret(address)))
}

/// The plugged repository. A folder is read again each time; a git address only when it is followed, never here.
pub async fn current(state: &AppState) -> ServiceResult<Option<Plugged>> {
    let Some((address, set_by_config)) = address(state).await? else { return Ok(None) };
    if let Some(error) = beside(state) {
        return Ok(Some(Plugged { address, repo: Repo::default(), changed: BTreeMap::new(), read_at: None, error: Some(error.text), set_by_config }));
    }
    let stored = q::get(&state.pool).await?.filter(|row| row.address == address);
    let row = match stored {
        // Unplugged since the address was looked up.
        None if state.config.mirror || !set_by_config => return Ok(None),
        _ if !state.config.mirror && is_folder(&address) => {
            let result = read(state, &address).await;
            record(state, &address, result, false).await?
        }
        Some(row) => row,
        // Nothing read of it yet: neither a conversation nor the screen waits for git.
        None => RepoRow { address: address.clone(), content: None, read_at: None, error: None },
    };
    let (kept, error) = match kept(Some(&row), &address) {
        Some(Err(e)) => {
            tracing::warn!(error = %e, "what was kept of the rules repository is unreadable");
            (Kept::default(), Some(UNREADABLE.to_string()))
        }
        kept => (kept.and_then(Result::ok).unwrap_or_default(), row.error),
    };
    Ok(Some(Plugged { address, repo: kept.repo, changed: kept.changed, read_at: row.read_at, error, set_by_config }))
}

fn not_from_the_screen(state: &AppState) -> ServiceResult<()> {
    match state.config.rules_repo {
        Some(_) => Err(ServiceError::BadRequest(shown!("The rules repository is set by the configuration (NIER_RULES_REPO)").into())),
        None => Ok(()),
    }
}

/// What was last read, without reading the repository again.
pub async fn last_read(state: &AppState) -> ServiceResult<Repo> {
    let Some((address, _)) = address(state).await? else { return Ok(Repo::default()) };
    if beside(state).is_some() {
        return Ok(Repo::default());
    }
    let row = q::get(&state.pool).await?;
    Ok(kept(row.as_ref(), &address).and_then(Result::ok).unwrap_or_default().repo)
}

/// Plugs a repository in, in place of the one before. Nothing changes when it cannot be read.
pub async fn plug(state: &AppState, address: &str) -> ServiceResult<()> {
    not_from_the_screen(state)?;
    let address = address.trim();
    if address.is_empty() {
        return Err(ServiceError::BadRequest(shown!("A git address or a folder").into()));
    }
    if net::holds_secret(address) {
        return Err(ServiceError::BadRequest(net::SECRET_IN_ADDRESS.into()));
    }
    if let Some(why) = beside(state) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, why));
    }
    let _turn = turn(address).await;
    let read = read(state, address).await.map_err(|problems| ServiceError::BadRequest(problems.join("; ")))?;
    record(state, address, Ok(read), true).await?;
    prune(state).await
}

/// Old versions of the texts go once no conversation that was given them can still go on.
async fn prune(state: &AppState) -> ServiceResult<()> {
    rules_repo::prune(&home(state), workers_q::oldest_open_session(&state.pool, now_ms()).await?);
    Ok(())
}

pub async fn unplug(state: &AppState) -> ServiceResult<()> {
    not_from_the_screen(state)?;
    q::delete(&state.pool).await?;
    state.bus.send(StreamMsg::Rules);
    Ok(())
}

/// Reads the plugged repository again.
pub async fn refresh(state: &AppState) -> ServiceResult<()> {
    let Some((wanted, _)) = address(state).await? else { return Ok(()) };
    let _turn = turn(&wanted).await;
    // Another one may have been plugged in while this read waited: it must not write over its texts.
    if address(state).await?.is_none_or(|(now, _)| now != wanted) {
        return Ok(());
    }
    let result = read(state, &wanted).await;
    record(state, &wanted, result, false).await?;
    prune(state).await
}

async fn due(state: &AppState) -> ServiceResult<bool> {
    let Some(row) = q::get(&state.pool).await? else { return Ok(true) };
    let unreadable = matches!(kept(Some(&row), &row.address), Some(Err(_)));
    Ok(unreadable || row.read_at.is_none_or(|at| now_ms() - at >= DAY_MS))
}

/// Looks at start, then once a day.
pub fn spawn_follow(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        {
            let _turn = FETCH.lock().await;
            rules_repo::clean(&home(&state));
        }
        let mut look = true;
        loop {
            if look && let Err(e) = refresh(&state).await {
                tracing::warn!(error = %e, "the rules repository was not read");
            }
            tokio::time::sleep(LOOK).await;
            look = due(&state).await.unwrap_or(true);
        }
    })
}
