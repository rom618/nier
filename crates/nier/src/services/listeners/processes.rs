//! The commands running now, noted in the database: a stop of Nier does not end them on Linux and Mac. Nor does it remove the files of their runs.
use crate::AppState;
use crate::db::listeners::process as q;
use crate::error::ServiceResult;
use crate::platform::group;
use std::io;
use std::path::{Path, PathBuf};
use tokio::process::Child;

/// Where the files of the runs are: the signals a command reads and, on Windows, its script.
pub fn files_dir(state: &AppState) -> PathBuf {
    state.config.db_path.parent().unwrap_or(Path::new(".")).join("listener-runs")
}

/// Run once at start, before any listener runs: removes the files a stop left.
pub fn clear_files(state: &AppState) -> io::Result<()> {
    match std::fs::remove_dir_all(files_dir(state)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Notes a command just started; what to give `over` once it ended.
pub async fn note(state: &AppState, child: &Child) -> Option<u32> {
    let (pid, born) = group::born(child)?;
    match q::add(&state.pool, pid, born).await {
        Ok(()) => Some(pid),
        Err(e) => {
            tracing::warn!(error = %e, pid, "a command was not noted: a stop of Nier would leave it running");
            None
        }
    }
}

pub async fn over(state: &AppState, noted: Option<u32>) {
    let Some(pid) = noted else { return };
    if let Err(e) = q::remove(&state.pool, pid).await {
        tracing::warn!(error = %e, pid, "an ended command stays noted");
    }
}

/// Run once at start: stops what the run before left running.
pub async fn stop_left(state: &AppState) -> ServiceResult<()> {
    for (pid, born) in q::all(&state.pool).await? {
        group::stop_left(pid, born as u64);
        q::remove(&state.pool, pid).await?;
    }
    Ok(())
}
