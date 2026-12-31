//! The secrets sites gave, in a private file: never in the database, a log or an error.
use crate::AppState;
use crate::db::listeners::ListenerRow;
use crate::error::{ServiceError, ServiceResult};
use crate::platform::files;
use crate::util::sync::lock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;

static ONE: Mutex<()> = Mutex::new(());

#[derive(Clone, Serialize, Deserialize)]
pub struct Pasted {
    pub secret: String,
    /// Sent by the site itself, which may ask for it back: only then is it shown again.
    pub from_site: bool,
}

type Kept = BTreeMap<String, Pasted>;

fn broken(why: impl std::fmt::Display) -> ServiceError {
    ServiceError::Internal(format!("the file of pasted secrets: {why}"))
}

fn read(state: &AppState) -> ServiceResult<Kept> {
    match std::fs::read(state.config.hook_secrets_path()) {
        // What the parser says may quote the file.
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| broken("it is not what Nier wrote")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::new()),
        Err(e) => Err(broken(e)),
    }
}

fn write(state: &AppState, kept: &Kept) -> ServiceResult<()> {
    let path = state.config.hook_secrets_path();
    let new = path.with_extension("json.new");
    let bytes = serde_json::to_vec(kept).map_err(|_| broken("it cannot be written"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(broken)?;
    }
    files::write_private(&new, &bytes).map_err(broken)?;
    std::fs::rename(&new, &path).map_err(broken)
}

pub fn get(state: &AppState, hook_id: &str) -> ServiceResult<Option<Pasted>> {
    let _one = lock(&ONE);
    Ok(read(state)?.remove(hook_id))
}

pub fn put(state: &AppState, hook_id: &str, secret: &str, from_site: bool) -> ServiceResult<()> {
    let _one = lock(&ONE);
    let mut kept = read(state)?;
    kept.insert(hook_id.to_string(), Pasted { secret: secret.to_string(), from_site });
    write(state, &kept)
}

/// Keeps the secret a site sent, unless one is kept already.
pub fn keep_first(state: &AppState, hook_id: &str, secret: &str) -> ServiceResult<bool> {
    let _one = lock(&ONE);
    let mut kept = read(state)?;
    if kept.contains_key(hook_id) {
        return Ok(false);
    }
    kept.insert(hook_id.to_string(), Pasted { secret: secret.to_string(), from_site: true });
    write(state, &kept)?;
    Ok(true)
}

pub fn remove(state: &AppState, hook_id: &str) -> ServiceResult<()> {
    let _one = lock(&ONE);
    let mut kept = read(state)?;
    if kept.remove(hook_id).is_some() {
        write(state, &kept)?;
    }
    Ok(())
}

/// Whether the secret of this listener's site is stored.
pub fn stored(state: &AppState, row: &ListenerRow) -> ServiceResult<bool> {
    match (row.proof.as_deref(), row.hook_id.as_deref()) {
        (Some("pasted"), Some(hook_id)) => Ok(get(state, hook_id)?.is_some()),
        _ => Ok(false),
    }
}

/// Removes the secret of a listener that takes it from its site.
pub fn forget(state: &AppState, row: &ListenerRow) -> ServiceResult<()> {
    match (row.proof.as_deref(), row.hook_id.as_deref()) {
        (Some("pasted"), Some(hook_id)) => remove(state, hook_id),
        _ => Ok(()),
    }
}
