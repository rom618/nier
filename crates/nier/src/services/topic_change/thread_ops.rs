use super::{After, Before, Change, ChangeOut, apply};
use crate::db::agent as aq;
use crate::db::now_ms;
use crate::db::topics::TopicRow;
use crate::services::change_log::writing;
use crate::AppState;
use crate::db::topics as q;
use crate::error::{ServiceError, ServiceResult};

pub async fn move_thread(state: &AppState, thread_id: i64, to_topic: i64, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::MoveThread { thread_id, to_topic }, actor, None, dry_run).await
}

pub async fn rename_thread(state: &AppState, thread_id: i64, title: &str, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::RenameThread { thread_id, title: title.to_string() }, actor, None, dry_run).await
}

pub async fn archive_thread(state: &AppState, thread_id: i64, archived: bool, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::ArchiveThread { thread_id, archived }, actor, None, dry_run).await
}

pub(super) enum Write<'a> {
    Rename(&'a str),
    ThreadTitle(i64, &'a str),
    ThreadArchived(i64, bool),
    Move(i64, i64),
}

/// A change and its line in the change log, together.
pub(super) async fn write_logged(state: &AppState, topic: &TopicRow, change: &Change, write: Write<'_>, target: Option<&str>, (before, after): (&Before, &After), (actor, proposal_id): (&str, Option<i64>)) -> ServiceResult<i64> {
    let before_json = serde_json::to_string(before).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = serde_json::to_string(after).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let mut tx = writing(state, actor, Some(topic.id)).await?;
    match write {
        Write::Rename(name) => q::rename_in(&mut tx, topic.id, name, now_ms()).await?,
        Write::ThreadTitle(thread, title) => q::set_thread_title_in(&mut tx, thread, title).await?,
        Write::ThreadArchived(thread, archived) => q::set_thread_archived_in(&mut tx, thread, archived).await?,
        Write::Move(thread, to) => q::move_thread_in(&mut tx, thread, to).await?,
    }
    let line = aq::NewApplied { proposal_id, action: change.action(), topic_id: Some(topic.id), target, before_json: &before_json, after_json: &after_json, actor, now: now_ms() };
    let id = aq::insert_applied_in(&mut tx, &line).await?;
    tx.commit().await?;
    Ok(id)
}
