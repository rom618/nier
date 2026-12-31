//! A change of a topic's goal, notes or doc page, in the change log, and its undo.

use crate::util::said::{Said};
use axum::http::StatusCode;
use crate::util::said::said;
use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::now_ms;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::change_log::{after_json, run_of, writing};
use crate::services::stream::StreamMsg;
use crate::services::topics::{self, InfoPatch, TopicView};
use serde::{Deserialize, Serialize};

pub const ACTION: &str = "topic_info";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

fn fields(t: &tq::TopicRow) -> [(&'static str, &Option<String>); 3] {
    [("goal", &t.goal), ("notes", &t.notes), ("doc_page", &t.doc_page)]
}

/// What a topic holds in a field of the log.
pub fn field<'a>(t: &'a tq::TopicRow, name: &str) -> Option<&'a String> {
    fields(t).into_iter().find(|(n, _)| *n == name).and_then(|(_, value)| value.as_ref())
}

pub fn changes_of(row: &AppliedRow) -> ServiceResult<Vec<FieldChange>> {
    serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))
}

/// Writes the fields and, when one differs, the line of the change log, together.
pub async fn set(state: &AppState, topic_id: i64, patch: InfoPatch, actor: &str) -> ServiceResult<(TopicView, Option<i64>)> {
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let (goal, notes, doc_page) = topics::checked_info(state, &topic, patch)?;
    let mut after = topic.clone();
    (after.goal, after.notes, after.doc_page) = (goal.clone(), notes.clone(), doc_page.clone());
    let changed: Vec<FieldChange> = fields(&topic).into_iter().zip(fields(&after)).filter(|(old, new)| old.1 != new.1).map(|((field, old), (_, new))| FieldChange { field: field.into(), before: old.clone(), after: new.clone() }).collect();
    let names: Vec<&str> = changed.iter().map(|c| c.field.as_str()).collect();
    let summary = said!("set {fields} of {topic}", fields = names.join(", "), topic = topic.name);
    let before_json = serde_json::to_string(&changed).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = after_json(&summary, Vec::new())?;
    let target = topic_id.to_string();
    let now = now_ms();
    if run_of(actor).is_some() && changed.iter().any(|c| c.field == "goal") && !may_rewrite_goal(state, &topic, actor).await? {
        return Err(ServiceError::Told(StatusCode::FORBIDDEN, said!("{name} already has a goal", name = topic.name)));
    }
    let mut tx = writing(state, actor, Some(topic_id)).await?;
    if !tq::restore_info_in(&mut tx, &topic, &after, now).await? {
        return Err(ServiceError::Told(StatusCode::CONFLICT, said!("{name} was changed since you read it", name = topic.name)));
    }
    let applied = match changed.is_empty() {
        true => None,
        false => Some(aq::insert_applied_in(&mut tx, &aq::NewApplied { proposal_id: None, action: ACTION, topic_id: Some(topic_id), target: Some(&target), before_json: &before_json, after_json: &after_json, actor, now }).await?),
    };
    tx.commit().await?;
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    Ok((topics::view(state, topic).await?, applied))
}

/// Whether an update may write a goal here: there is none, or it is one this actor wrote.
pub async fn may_rewrite_goal(state: &AppState, topic: &tq::TopicRow, actor: &str) -> ServiceResult<bool> {
    let Some(goal) = topic.goal.as_ref().filter(|g| !g.trim().is_empty()) else { return Ok(true) };
    for row in aq::applied_of_actor(&state.pool, actor).await?.iter().filter(|r| r.undone.is_none() && r.action == ACTION && r.topic_id == Some(topic.id)) {
        if changes_of(row)?.iter().any(|c| c.field == "goal" && c.after.as_ref() == Some(goal)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Puts back only the fields the change touched, and only those that still hold what it wrote.
pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<Said>) -> ServiceResult<()> {
    let topic_id = row.topic_id.ok_or_else(|| ServiceError::Internal("applied record has no topic".into()))?;
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let mut back = topic.clone();
    for change in changes_of(row)? {
        let (current, slot) = match change.field.as_str() {
            "goal" => (&topic.goal, &mut back.goal),
            "notes" => (&topic.notes, &mut back.notes),
            "doc_page" => (&topic.doc_page, &mut back.doc_page),
            other => return Err(ServiceError::Internal(format!("unknown info field {other}"))),
        };
        if *current != change.after {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("the {field} of {name} was changed since; undo refused", field = change.field, name = topic.name)));
        }
        *slot = change.before;
        changes.push(said!("set the {field} of {topic} back", field = change.field, topic = topic.name));
    }
    if dry_run {
        return Ok(());
    }
    if !tq::restore_info(&state.pool, &topic, &back, now_ms()).await? {
        return Err(ServiceError::Told(StatusCode::CONFLICT, said!("{name} was changed since; undo refused", name = topic.name)));
    }
    state.bus.send(StreamMsg::Topics);
    Ok(())
}
