use crate::util::said::{Said, said, shown};
use crate::AppState;
use crate::db::now_ms;
use crate::db::pending::{self as q, PendingRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{self, Append};
use crate::services::pending_preface;
use crate::services::pending_decision::*;
use crate::services::ports::WorkerControl;
use serde_json::{Value, json};

/// How long a permission hook keeps trying to reach Nier again (a restart), and how long a restarted Nier waits for it before expiring what it held.
pub const HOOK_RECONNECT: std::time::Duration = std::time::Duration::from_secs(120);
pub const ALREADY_SENT: &str = "The person's answers to these questions were already sent to you as a message.";
pub const WHY_NOT_ASKED_AGAIN: &str = shown!("the agent did not ask again after Nier restarted");

pub fn held_by_hook(row: &PendingRow) -> bool {
    row.kind == "permission" || serde_json::from_str::<Value>(&row.payload_json).is_ok_and(|p| p.get("questions").is_some() && p.get("no_wait").is_none())
}

/// The open row this hook already asked before a restart, else one with the same request that no hook holds.
pub async fn asked_before(state: &AppState, worker_id: i64, kind: &str, stored: &Value, hook_id: Option<&str>) -> ServiceResult<Option<PendingRow>> {
    let mut open: Vec<_> = q::list_open(&state.pool).await?.into_iter().filter(|r| r.worker_id == Some(worker_id) && r.kind == kind && !state.pending_waiters.holds(r.id)).collect();
    let own = hook_id.and_then(|h| open.iter().position(|r| pending_preface::hook_of(&r.payload_json).as_deref() == Some(h)));
    let Some(at) = own.or_else(|| open.iter().position(|r| pending_preface::same_payload(&r.payload_json, stored))) else { return Ok(None) };
    let row = open.swap_remove(at);
    Ok(q::rehold(&state.pool, row.id, hook_id).await?.then_some(row))
}

pub async fn remember_always(state: &AppState, row: &PendingRow, payload: &Value, a: &AnswerIn) {
    if a.choice.as_deref() == Some(ALLOW_ALWAYS) && let Err(e) = remember_rules(state, row.thread_id, payload).await {
        tracing::warn!(error = %e, pending_id = row.id, "allow always rules were not saved for the topic");
    }
}

/// What an allowed permission still needs once its hook was told: the plan dialog closed, the person's comment sent.
pub async fn follow_up(state: &AppState, row: &PendingRow, payload: &Value, a: &AnswerIn) {
    if allows(payload, a) != Some(true) {
        return;
    }
    if crate::services::form_view::is_plan(payload) && let Some(key) = crate::services::form_view::plan_dialog_key(a.choice.as_deref()) {
        crate::services::plan_dialog::close_after_allow(state, row.thread_id, key);
    }
    if let Some(note) = said(a) {
        let text = format!("Comment on the permission you just got: {note}");
        if let Err(e) = state.send_message(row.thread_id, &text).await {
            tracing::warn!(error = %e, pending_id = row.id, "comment on an allowed permission was not delivered");
        }
    }
}

/// The answers of a form no hook waits for, as a message.
pub async fn send_form(state: &AppState, row: &PendingRow, payload: &Value, a: &AnswerIn) -> bool {
    if row.hook_lost && let Err(e) = state.dismiss_dialog(row.thread_id).await {
        tracing::warn!(error = %e, pending_id = row.id, "the question dialog was not closed before the answers were sent");
    }
    let (paste, context) = form_answers_paste(row.id, payload, a);
    let sent = state.send_answer(row.thread_id, paste.as_deref(), &context).await.is_ok();
    if sent && let Err(e) = q::set_sent_as_message(&state.pool, row.id).await {
        tracing::warn!(error = %e, pending_id = row.id, "answers sent as a message were not marked");
    }
    sent
}

async fn remember_rules(state: &AppState, thread_id: i64, payload: &Value) -> ServiceResult<()> {
    let thread = crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    crate::services::perm_rules::record(state, thread.topic_id, &always_rule_strings(payload)).await
}

/// True while the hook of `row`, cut by a restart, is still expected to ask again.
pub fn awaited(state: &AppState, row: &PendingRow, payload: &Value) -> bool {
    held_by_hook(row) && !row.hook_lost && payload["hook_id"].is_string() && state.pending_waiters.never_held(row.id)
}

/// What the person already answered to this very hook, which did not hear it.
pub async fn answer_for(state: &AppState, worker_id: i64, hook_id: &str) -> ServiceResult<Option<Decision>> {
    let since = now_ms() - HOOK_RECONNECT.as_millis() as i64;
    let Some(row) = q::answered_for_hook(&state.pool, worker_id, hook_id, since).await? else { return Ok(None) };
    let stored = answer_of(&row)?;
    if stored.get("expired").or(stored.get("withdrawn")).is_some() {
        return Ok(None);
    }
    let first = q::claim_early(&state.pool, row.id).await?;
    tracing::info!(target: "applog", component = "pending", thread = row.thread_id, worker = worker_id, pending = row.id, first, "early answer handed to its hook");
    if stored.get("overtaken").is_some() {
        return Ok(Some(takeover_decision(stored["seen"] != json!(false))));
    }
    if stored["sent_as_message"] == json!(true) {
        return Ok(Some(Decision { allow: false, message: Some(ALREADY_SENT.into()), ..Default::default() }));
    }
    let a: AnswerIn = serde_json::from_value(stored).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
    if row.kind == "question" {
        return Ok(Some(form_decision(&payload, &a)));
    }
    let decision = permission_decision(&payload, &a);
    if first {
        remember_always(state, &row, &payload, &a).await;
        let state = state.clone();
        tokio::spawn(async move { follow_up(&state, &row, &payload, &a).await });
    }
    Ok(Some(decision))
}

/// The hooks had their time to come back: what a form was answered goes to the agent as a message, and a lost permission is said.
pub async fn give_up(state: &AppState) -> ServiceResult<()> {
    for row in q::list_early(&state.pool).await? {
        let stored = answer_of(&row)?;
        if !q::claim_early(&state.pool, row.id).await? || stored.get("overtaken").is_some() {
            continue;
        }
        let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
        if row.kind == "question" {
            let a: AnswerIn = serde_json::from_value(stored).map_err(|e| ServiceError::Internal(e.to_string()))?;
            send_form(state, &row, &payload, &a).await;
            continue;
        }
        let notice = undelivered_said(&crate::services::form_view::permission_summary(&payload));
        conversation::append(state, Append { thread_id: row.thread_id, kind: "notice", role: "system", body: notice.body(), internal: false, source_uuid: None, ts: None }).await?;
    }
    Ok(())
}

pub fn undelivered_notice(summary: &str) -> String {
    undelivered_said(summary).text
}

fn undelivered_said(summary: &str) -> Said {
    said!("Your answer to \"{summary}\" did not reach the agent ({why}); ask the agent to run it again if it is still needed.", summary = summary, why = Said::fixed(WHY_NOT_ASKED_AGAIN))
}

fn answer_of(row: &PendingRow) -> ServiceResult<Value> {
    serde_json::from_str(row.answer_json.as_deref().unwrap_or("null")).map_err(|e| ServiceError::Internal(e.to_string()))
}
