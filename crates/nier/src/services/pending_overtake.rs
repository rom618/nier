use crate::util::said::{Said, said};
use crate::AppState;
use crate::db::items::{self as items_q, By};
use crate::db::now_ms;
use crate::db::pending as q;
use crate::error::ServiceResult;
use crate::services::conversation::{self, Append};
use crate::services::pending::{self, OVERTAKEN_LINE, PendingView};
pub use crate::services::pending_decision::{TAKEOVER_DENY, TAKEOVER_INTERRUPT, TAKEOVER_UNSEEN, takeover_decision};
use crate::services::ports::WorkerControl;
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Overtaken {
    pub pending_id: i64,
    pub kind: String,
    pub context: Option<String>,
    pub blocked: bool,
}

pub fn notice_text(summary: &str) -> String {
    notice_said(summary).text
}

fn notice_said(summary: &str) -> Said {
    said!("You wrote a message instead of answering \"{summary}\"; the agent was told to read it first.", summary = summary)
}

pub async fn agent_waits(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    Ok(q::count_waiting_for_thread(&state.pool, thread_id).await? > 0)
}

/// `unseen`: the items the person's screen was still hiding when they wrote.
pub async fn overtake_thread(state: &AppState, thread_id: i64, unseen: &[i64]) -> ServiceResult<Vec<Overtaken>> {
    let mut out = Vec::new();
    for row in q::list_open_for_thread(&state.pool, thread_id).await?.into_iter().filter(pending::held_by_hook) {
        if row.hook_lost && !state.pending_waiters.holds(row.id) && let Err(e) = state.dismiss_dialog(thread_id).await {
            tracing::warn!(error = %e, pending_id = row.id, "the question dialog was not closed; the form stays open");
            let context = Some(pending::form_context(row.id, &serde_json::from_str(&row.payload_json).unwrap_or(Value::Null)));
            out.push(Overtaken { pending_id: row.id, kind: row.kind, context, blocked: true });
            continue;
        }
        let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
        let item = items_q::by_pending(&state.pool, row.id).await?;
        let seen = !item.is_some_and(|i| unseen.contains(&i.id));
        let early = crate::services::pending_answer::awaited(state, &row, &payload);
        let stored = if early { json!({"overtaken": true, "seen": seen, "early": true}) } else { json!({"overtaken": true}) };
        if !q::answer(&state.pool, row.id, &stored.to_string(), "person", now_ms()).await? {
            continue;
        }
        let waiter = state.pending_waiters.take(row.id);
        if early && waiter.is_some() {
            q::claim_early(&state.pool, row.id).await?;
        }
        let kept = waiter.is_none() && row.hook_lost;
        let told = match waiter {
            Some(tx) => tx.send(takeover_decision(seen)).is_ok(),
            None => false,
        };
        let context = kept.then(|| pending::form_context(row.id, &payload));
        state.bus.send(StreamMsg::Pending { pending_id: row.id, thread_id, kind: row.kind.clone(), open: false });
        pending::close_for_pending(state, row.id, OVERTAKEN_LINE, By::Person).await?;
        let summary = PendingView::from(row.clone()).summary;
        let notice = Append { thread_id, kind: "notice", role: "system", body: notice_said(&summary).body(), internal: false, source_uuid: None, ts: None };
        conversation::append(state, notice).await?;
        tracing::info!(pending_id = row.id, thread_id, told_hook = told, "form overtaken by a message");
        out.push(Overtaken { pending_id: row.id, kind: row.kind, context, blocked: false });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::pending::decision_json;

    #[test]
    fn the_takeover_deny_tells_the_agent_to_read_the_message_first() {
        let v = decision_json(&takeover_decision(true));
        assert_eq!(v["allow"], false);
        assert!(v["message"].as_str().unwrap().starts_with("The person wrote a message instead of answering this form."));
        assert_eq!(v.get("interrupt").is_some(), TAKEOVER_INTERRUPT);
    }

    #[test]
    fn the_notice_names_the_form() {
        assert!(notice_text("Pick a color?").contains("\"Pick a color?\""));
    }
}
