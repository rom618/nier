//! What Claude Code says each session cost, kept for an API key only: a subscription's figure is not money paid.

use crate::AppState;
use crate::db::engine_costs;
use crate::error::ServiceResult;
use std::sync::atomic::Ordering;

/// `session` is a conversation's or one of its sub-agents': what either cost is the conversation's.
pub async fn record(state: &AppState, thread_id: i64, session: Option<&str>, usd: f64, now: i64) -> ServiceResult<()> {
    let Some(session) = session else { return Ok(()) };
    if state.accounts.api_key.load(Ordering::Relaxed) {
        engine_costs::add(&state.pool, thread_id, session, usd, now).await?;
    }
    Ok(())
}
