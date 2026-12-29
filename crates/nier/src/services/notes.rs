//! Facts and decisions Chat files to a topic: kept without waking it, and read with the next message the topic gets.

use crate::AppState;
use crate::db::items::{self as items_q, By, ItemRow};
use crate::db::notes as q;
use crate::db::now_ms;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{self, Append};
use crate::services::model::item::ItemResult;
use serde_json::{Value, json};

/// `what` of a route card that is a note.
pub const NOTE: &str = "note";

pub fn asked(data: Option<&Value>) -> bool {
    data.and_then(|d| d.get("note")).and_then(Value::as_bool) == Some(true)
}

/// The label of a route card's first button.
pub fn send_label(data: Option<&Value>, existing: bool, name: &str) -> ServiceResult<String> {
    match (asked(data), existing) {
        (true, true) => Ok(format!("Note it in {name}")),
        (true, false) => Err(ServiceError::BadRequest("a note goes to a topic that exists: give data.topic_id".into())),
        (false, true) => Ok(format!("Send to {name}")),
        (false, false) => Ok(format!("Create {name} and send")),
    }
}

/// The click on a note card: the note waits for the topic's next message, and Chat says so.
pub async fn keep(state: &AppState, item: &ItemRow, to: Option<i64>, edited: Option<&str>) -> ServiceResult<()> {
    let text = edited.or(item.body.as_deref()).map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| ServiceError::BadRequest("the note is empty".into()))?;
    let id = to.or(item.target_topic_id).ok_or_else(|| ServiceError::BadRequest("the note has no topic".into()))?;
    let topic = tq::get_topic(&state.pool, id).await?.ok_or_else(|| ServiceError::Conflict("that topic is gone".into()))?;
    if topic.state == "archived" || topic.kind == "chat" {
        return Err(ServiceError::Conflict(format!("{} takes no note", topic.name)));
    }
    crate::services::topic_roles::ensure_not_update(state, topic.id).await?;
    q::set_body(&state.pool, item.id, text).await?;
    let result = ItemResult { summary: format!("noted for {}", topic.name), name: Some(topic.name.clone()), topic_id: Some(topic.id), thread_id: None, created: false, event_id: None };
    let result = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
    if !items_q::close_with_result(&state.pool, item.id, &format!("noted for {}", topic.name), &result, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    if let Some(thread_id) = item.thread_id {
        let said = format!("Note kept for {}: it reads it with its next message.", topic.name);
        conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: json!({"text": said}), internal: false, source_uuid: None, ts: None }).await?;
    }
    Ok(())
}

/// The notes this message takes with it, claimed; a command takes none.
pub async fn due(state: &AppState, topic_id: i64, message: &str) -> ServiceResult<Vec<ItemRow>> {
    if message.starts_with(['/', '!']) {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    for id in q::due(&state.pool, topic_id).await? {
        rows.extend(items_q::get(&state.pool, id).await?);
    }
    Ok(state.lanes.claim_free(rows))
}

fn text_of(row: &ItemRow) -> &str {
    row.body.as_deref().unwrap_or_default()
}

/// What the topic's agent reads after the message.
pub fn block(rows: &[ItemRow]) -> Option<String> {
    let lines: Vec<String> = rows.iter().map(|r| format!("- {}", text_of(r))).collect();
    (!lines.is_empty()).then(|| format!("For your information, no work asked (noted in the user's Chat):\n{}", lines.join("\n")))
}

/// One folded line in the topic's conversation for each note.
pub async fn show(state: &AppState, thread_id: i64, rows: &[ItemRow]) -> ServiceResult<()> {
    for row in rows {
        conversation::append(state, Append { thread_id, kind: "note", role: "system", body: json!({"text": text_of(row)}), internal: false, source_uuid: None, ts: None }).await?;
    }
    Ok(())
}

pub async fn delivered(state: &AppState, rows: &[ItemRow], event_id: i64) -> ServiceResult<()> {
    for row in rows {
        q::set_delivered(&state.pool, row.id, event_id).await?;
    }
    state.lanes.release(rows);
    Ok(())
}
