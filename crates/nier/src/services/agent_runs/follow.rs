use super::{handle_of, stop_process};
use crate::AppState;
use crate::db::agent_runs::{self as q, RunRow};
use crate::db::{now_ms, topics as topics_q, transcripts as transcripts_q};
use crate::engine::{EngineEvent, EngineEventKind, EngineResult, FailKind, INTERRUPT_NOTICE, RULES_FILE, WorkerHandle, is_cut};
use crate::services::bugs::{self, BugKind};
use crate::util::said::shown;
use tokio::sync::mpsc::Receiver;

/// Attaches to the process of a run that outlived Nier.
pub(super) async fn again(state: &AppState, run: &RunRow) -> EngineResult<()> {
    let handle = handle_of(run);
    let last = q::last_uuid(&state.pool, run.id).await.map_err(|e| crate::engine::EngineError::Failed(e.to_string()))?;
    let handle = state.engine.attach_from(&handle.name, std::path::Path::new(&run.cwd), run.session_id.as_deref(), last.as_deref()).await?;
    let rx = state.engine.events(&handle).await?;
    spawn(state.clone(), run.id, handle, rx);
    Ok(())
}

pub(super) fn spawn(state: AppState, id: i64, handle: WorkerHandle, mut rx: Receiver<EngineEvent>) {
    tokio::spawn(async move {
        // What a re-attached engine reads below `restore_until` is stored already.
        let (mut restore_until, mut offset) = (0, 0);
        while let Some(event) = rx.recv().await {
            match event.kind {
                EngineEventKind::CatchUp { restore_until: until, .. } => (restore_until, offset) = (until, 0),
                EngineEventKind::Followed { offset: read } => {
                    let restoring = offset < restore_until;
                    offset = read;
                    if !restoring {
                        state.engine.followed(&handle, read).await;
                    }
                }
                EngineEventKind::CaughtUp => restore_until = 0,
                _ if offset < restore_until => {}
                _ => on_event(&state, id, &handle, event).await,
            }
        }
    });
}

async fn on_event(state: &AppState, id: i64, handle: &WorkerHandle, event: EngineEvent) {
    match &event.kind {
        EngineEventKind::Unknown { kind } => return bugs::report(state, BugKind::TranscriptUnknownType, Some(kind), &format!("transcript line type {kind} is not known")).await,
        EngineEventKind::Unreadable { message } => return bugs::report(state, BugKind::TranscriptUnreadable, None, message).await,
        EngineEventKind::Limits { plan, windows } => return crate::services::workers::keep_meter(state, plan.as_deref(), windows, now_ms()).await,
        EngineEventKind::Skills { .. } | EngineEventKind::ContextWindow { .. } | EngineEventKind::ContextPercent { .. } | EngineEventKind::ContextUsed { .. } => return,
        // A `Failed` without uuid repeats an answer already stored.
        EngineEventKind::Failed { .. } if event.uuid.is_none() => {}
        _ => {
            if let Err(e) = q::append(&state.pool, id, &event, now_ms()).await {
                bugs::report(state, BugKind::DbWriteFailed, None, &format!("event of sub-agent {id} not written: {e}")).await;
            }
        }
    }
    remember_session(state, id, handle).await;
    match &event.kind {
        EngineEventKind::TurnEnd => done(state, id, handle).await,
        EngineEventKind::UserText { text } if text.starts_with(INTERRUPT_NOTICE) => fail(state, id, FailKind::Interrupted, text).await,
        EngineEventKind::Failed { kind, text } => fail(state, id, *kind, text).await,
        EngineEventKind::Cut { text } => fail(state, id, FailKind::Other, text).await,
        kind if is_cut(kind) => fail(state, id, FailKind::Other, shown!("its answer was cut")).await,
        _ => {}
    }
}

/// Keeps the engine's session on the run, and lists it as Nier's so that the scanner does not offer it for sorting.
pub(super) async fn remember_session(state: &AppState, id: i64, handle: &WorkerHandle) {
    if let Err(e) = write_session(state, id, handle).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("session of sub-agent {id} not written: {e}")).await;
    }
}

async fn write_session(state: &AppState, id: i64, handle: &WorkerHandle) -> Result<(), crate::db::DbError> {
    let Some(run) = q::get(&state.pool, id).await?.filter(|r| r.session_id.is_none()) else { return Ok(()) };
    let Some(session) = state.engine.session_id(handle).await else { return Ok(()) };
    q::set_session(&state.pool, id, &session).await?;
    if !crate::engine::profile_of(&run.engine).is_some_and(|p| p.records_sessions) {
        return Ok(());
    }
    let Some(thread) = topics_q::get_thread(&state.pool, run.thread_id).await? else { return Ok(()) };
    transcripts_q::upsert_nier(&state.pool, &run.engine, &session, thread.topic_id, thread.id, &run.cwd, now_ms()).await
}

/// The turn ended with an answer: the process is stopped unless a message takes the run back to work.
async fn done(state: &AppState, id: i64, handle: &WorkerHandle) {
    // A message is sent under the gate: the engine has it here, or it finds the run done and takes it back to work.
    let _gate = state.runs.gate.lock().await;
    if state.engine.working(handle).await {
        return;
    }
    match q::to_state(&state.pool, id, &["running"], "done", None, now_ms()).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => return bugs::report(state, BugKind::DbWriteFailed, None, &format!("end of sub-agent {id} not written: {e}")).await,
    }
    let (state, handle) = (state.clone(), handle.clone());
    tokio::spawn(async move {
        tokio::time::sleep(state.runs.linger).await;
        let _gate = state.runs.gate.lock().await;
        if matches!(q::get(&state.pool, id).await, Ok(Some(run)) if run.state == "done") {
            finish_process(&state, id, &handle).await;
        }
    });
}

pub(super) async fn finish_process(state: &AppState, id: i64, handle: &WorkerHandle) {
    stop_process(state, handle).await;
    let rules = state.config.workers_dir.join(format!("sub-{id}")).join(RULES_FILE);
    if let Err(e) = std::fs::remove_file(&rules)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, file = %rules.display(), "rules file not removed");
    }
}

/// A run at work fails with its reason, and its process is stopped.
pub(super) async fn fail(state: &AppState, id: i64, kind: FailKind, text: &str) {
    if let Err(e) = write_failure(state, id, kind, text).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("failure of sub-agent {id} not written: {e}")).await;
    }
}

async fn write_failure(state: &AppState, id: i64, kind: FailKind, text: &str) -> Result<(), crate::db::DbError> {
    let word = serde_json::to_value(kind).map_err(|e| crate::db::DbError::Encode(e.into()))?;
    let word = word.as_str().unwrap_or("other");
    if q::to_state(&state.pool, id, &["running"], "failed", Some((word, text)), now_ms()).await?
        && let Some(run) = q::get(&state.pool, id).await?
    {
        finish_process(state, id, &handle_of(&run)).await;
    }
    Ok(())
}
