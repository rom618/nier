use super::projection::{self, DbState};
use crate::util::said::shown;
use crate::AppState;
use crate::db::agent_runs as runs_q;
use crate::db::{now_ms, pending as pending_q, topics as topics_q};
use crate::engine::WorkerHandle;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::{self};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::{self, Append};
use serde_json::json;
use std::sync::Arc;
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Summary,
    /// Keep the worker when the model never answers, so that a later sweep tries again.
    SummaryIfAnswered,
    Nothing,
}

pub async fn swap(state: &AppState, running: &Arc<Running>) -> Result<Summary, SwapError> {
    swap_to(state, running, None).await
}

pub(super) async fn swap_folder(state: &AppState, running: &Running) -> Result<Option<std::path::PathBuf>, SwapError> {
    if pending_q::count_waiting_for_thread(&state.pool, running.thread_id).await? > 0 {
        return Err(SwapError::Busy(shown!("the agent waits for an answer; answer it first")));
    }
    let Some(thread) = topics_q::get_thread(&state.pool, running.thread_id).await? else { return Ok(None) };
    Ok(topics_q::get_topic(&state.pool, thread.topic_id).await?.map(|t| std::path::PathBuf::from(t.folder)))
}

/// The swap of a conversation nobody waits for; on a cold cache nothing is asked of the model.
pub(super) async fn swap_idle(state: &AppState, running: &Arc<Running>, cold: bool) -> Result<Summary, SwapError> {
    if super::control::sub_agents_run(state, running.thread_id).await {
        return Err(SwapError::Busy(shown!("sub-agents are still running")));
    }
    swap_with(state, running, None, if cold { Ask::Nothing } else { Ask::SummaryIfAnswered }).await
}

pub async fn swap_to(state: &AppState, running: &Arc<Running>, engine: Option<&str>) -> Result<Summary, SwapError> {
    swap_with(state, running, engine, Ask::Summary).await
}

async fn swap_with(state: &AppState, running: &Arc<Running>, engine: Option<&str>, ask: Ask) -> Result<Summary, SwapError> {
    if background_agents_run(state, running).await {
        return Err(SwapError::Busy(shown!("background agents are still running; try again when they finish")));
    }
    if let Some(why) = running.apply(WorkerEvent::SwapBegin, now_ms()).refused {
        return Err(SwapError::Busy(why));
    }
    let folder = match swap_folder(state, running).await {
        Ok(folder) => folder,
        Err(e) => {
            abort_swap(state, running);
            return Err(e);
        }
    };
    if let Err(e) = projection::project(&state.pool, running.worker_id, DbState::Stopping).await {
        bugs::report_with(state, BugKind::DbWriteFailed, None, &format!("stopping state write failed during swap of thread {}: {e}", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
        abort_swap(state, running);
        return Err(e.into());
    }
    broadcast_state(state, running.thread_id, "stopping");
    let answered = running.read(|s| s.last_usage);
    let asked = match ask {
        Ask::Nothing => None,
        _ => Some(ask_summary(state, running, folder).await),
    };
    let summary = match asked {
        None => Summary::Missing,
        Some(Ok(())) => Summary::Written,
        Some(Err(why)) if ask == Ask::SummaryIfAnswered && running.read(|s| s.working && s.last_usage == answered) => {
            tracing::warn!(target: "applog", component = "workers", thread = running.thread_id, worker = running.worker_id, reason = "no_answer", error = why, "idle swap put off");
            keep_warm(state, running).await;
            return Err(SwapError::Busy(shown!("the model did not answer; the conversation is kept and tried again later")));
        }
        Some(Err(why)) => {
            bugs::report_with(state, BugKind::BootstrapNoHandoff, None, &format!("swap of thread {} went on without a handoff file ({why})", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
            Summary::Missing
        }
    };
    if let Some(engine) = engine
        && let Err(e) = topics_q::set_thread_engine(&state.pool, running.thread_id, engine, now_ms()).await
    {
        bugs::report_with(state, BugKind::DbWriteFailed, None, &format!("engine write failed during swap of thread {}: {e}", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
        keep_warm(state, running).await;
        return Err(e.into());
    }
    let _ = state.engine.stop(&running.handle).await;
    mark_dead(state, running, "cold").await;
    tracing::info!(target: "applog", component = "workers", thread = running.thread_id, worker = running.worker_id, reason = if engine.is_some() { "engine_change" } else { "swap" }, "worker stop");
    Ok(summary)
}

async fn ask_summary(state: &AppState, running: &Running, folder: Option<std::path::PathBuf>) -> Result<(), String> {
    let folder = folder.ok_or("its topic folder was not found")?;
    let path = bootstrap::thread_handoff_dir(&folder, running.thread_id).join(format!("handoff-{}.md", now_ms()));
    let seen = running.read(|s| s.lines_seen);
    tokio::select! {
        written = state.engine.request_handoff(&running.handle, &path) => written.map_err(|e| e.to_string()),
        why = turn_ended(running, seen, state.config.handoff_grace_ms) => Err(why),
    }
}

async fn turn_ended(running: &Running, seen: u64, grace_ms: u64) -> String {
    while running.read(|s| s.lines_at_turn_end) <= seen {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(grace_ms)).await;
    "the agent's turn ended without writing it".to_string()
}

fn abort_swap(state: &AppState, running: &Running) {
    running.apply(WorkerEvent::SwapAborted, now_ms());
    state.workers.notify_changed();
}

async fn keep_warm(state: &AppState, running: &Running) {
    abort_swap(state, running);
    if let Err(e) = projection::project(&state.pool, running.worker_id, DbState::Warm).await {
        bugs::report_with(state, BugKind::DbWriteFailed, None, &format!("warm state write failed after an aborted swap of thread {}: {e}", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
    }
    broadcast_state(state, running.thread_id, "warm");
}

pub const SWAP_TEXT: &str = shown!("Restarted from a summary");
pub const SWAP_NO_SUMMARY_TEXT: &str = shown!("Restarted from the record (the previous agent wrote no summary)");

pub(super) async fn mark_swap(state: &AppState, running: &Running, summary: Summary, cold: bool) {
    let context = crate::services::live::context_tokens(state, running).await;
    let session = running.read(|s| s.session_id.clone());
    let tokens = (context > 0).then_some(context);
    tracing::info!(target: "applog", component = "workers", thread = running.thread_id, worker = running.worker_id, context_tokens = context, "worker swap");
    let mut body = json!({"kind": "swap", "text": if summary == Summary::Written { SWAP_TEXT } else { SWAP_NO_SUMMARY_TEXT }, "session_id": session, "context_tokens": tokens, "engine": running.engine});
    if cold {
        body["cold"] = true.into();
    }
    if let Err(e) = conversation::append(state, Append { thread_id: running.thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("swap marker write failed: {e}")).await;
    }
}

/// Stops the thread's sub-agents; nothing of them is sent back to a conversation being retired.
async fn retire_runs(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let mut stopped = Vec::new();
    for run in runs_q::of_thread(&state.pool, thread_id).await? {
        if !runs_q::to_state(&state.pool, run.id, &["queued", "running"], "stopped", None, now_ms()).await? {
            continue;
        }
        let handle = WorkerHandle { name: crate::engine::multi::run_name(&run.engine, run.id) };
        if state.engine.alive(&handle).await {
            state.engine.stop(&handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
        }
        stopped.push(run.id);
    }
    runs_q::take_results(&state.pool, thread_id, Some(&stopped), now_ms()).await?;
    Ok(())
}

pub async fn retire_thread(state: &AppState, thread_id: i64) {
    if let Err(e) = retire_runs(state, thread_id).await {
        tracing::warn!(error = %e, thread_id, "sub-agents were not stopped");
    }
    if let Err(e) = stop_thread(state, thread_id).await {
        tracing::warn!(error = %e, thread_id, "the worker was not retired");
    }
}

pub async fn stop_thread(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    match state.workers.get(thread_id) {
        Some(running) => swap(state, &running).await.map(drop).map_err(Into::into),
        None => Ok(()),
    }
}
