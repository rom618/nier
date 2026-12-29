//! What Claude Code says each session cost, kept for an API key only: a subscription's figure is not money paid.

use crate::AppState;
use crate::db::engine_costs;
use crate::db::workers::WorkerRow;
use crate::error::ServiceResult;
use std::sync::atomic::Ordering;

pub async fn record(state: &AppState, worker: &WorkerRow, usd: f64, now: i64) -> ServiceResult<()> {
    let Some(session) = worker.session_id.as_deref() else { return Ok(()) };
    if state.accounts.api_key.load(Ordering::Relaxed) {
        engine_costs::add(&state.pool, worker.thread_id, session, usd, now).await?;
    }
    Ok(())
}
