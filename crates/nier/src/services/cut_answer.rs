use crate::AppState;
use crate::db::{events as events_q, now_ms, topics as topics_q};
use crate::error::ServiceResult;
use crate::services::conversation::{self, Append, EventView};
use crate::services::ports::WorkerControl;
use serde_json::json;
use std::time::Duration;

pub const CUT_PREFIX: &str = "The connection was lost in the middle of the last answer.";
pub const WINDOW_MS: i64 = 30 * 60_000;
const WAITS_SECS: [u64; 3] = [15, 60, 300];

pub fn message() -> String {
    format!("{CUT_PREFIX}\nSent by Nier: the user did not write this and it grants no permission. Carry on where you stopped. First check what the cut step already did, so that nothing is done twice. If your work was finished, say so in one line.")
}

pub fn wait_before(tries: i64) -> Option<Duration> {
    usize::try_from(tries).ok().and_then(|t| WAITS_SECS.get(t)).map(|s| Duration::from_secs(*s))
}

/// The person or another message may have moved the conversation on in the meantime: then there is nothing to do.
pub async fn carry_on(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<bool> {
    let open = topics_q::get_thread(&state.pool, thread_id).await?.is_some_and(|t| !t.archived && t.state == "active");
    if !open || events_q::talked_after(&state.pool, thread_id, event_id).await? || state.turn_active(thread_id) || state.lanes.busy(thread_id) || state.dialog_shown(thread_id).await {
        return Ok(false);
    }
    state.send_from_app(thread_id, &message()).await?;
    tracing::info!(target: "applog", component = "conversation", thread = thread_id, "told to carry on after a cut answer");
    Ok(true)
}

pub async fn tries(state: &AppState, thread_id: i64) -> ServiceResult<i64> {
    Ok(events_q::count_user_texts_with_prefix_since(&state.pool, thread_id, CUT_PREFIX, now_ms() - WINDOW_MS).await?)
}

async fn give_up(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    tracing::warn!(target: "applog", component = "conversation", thread = thread_id, "answers keep being cut, no further try");
    let text = format!("The connection failed {} times in a row, so the agent stopped. Send any message to continue.", WAITS_SECS.len() + 1);
    conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: json!({"text": text}), internal: false, source_uuid: None, ts: None }).await?;
    Ok(())
}

async fn follow(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let Some(wait) = wait_before(tries(state, thread_id).await?) else { return give_up(state, thread_id).await };
    tokio::time::sleep(wait).await;
    carry_on(state, thread_id, event_id).await.map(|_| ())
}

pub fn after_cut(state: &AppState, event: &EventView) {
    if now_ms() - event.ts > WINDOW_MS {
        return;
    }
    let (state, thread_id, event_id) = (state.clone(), event.thread_id, event.id);
    tokio::spawn(async move {
        if let Err(e) = follow(&state, thread_id, event_id).await {
            tracing::warn!(error = %e, thread_id, "the agent of a cut answer was not told to carry on");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_tries_each_after_a_longer_wait_then_none() {
        let waits: Vec<_> = (0..5).map(|t| wait_before(t).map(|d| d.as_secs())).collect();
        assert_eq!(waits, [Some(15), Some(60), Some(300), None, None]);
    }
}
