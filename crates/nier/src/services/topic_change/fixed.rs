use super::Change;
use crate::AppState;
use crate::db::topics::{self as tq, TopicRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_roles::ensure_free;

pub(super) async fn topic_for(state: &AppState, topic_id: i64, change: &Change) -> ServiceResult<TopicRow> {
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target = match change {
        Change::RenameThread { .. } | Change::ArchiveThread { .. } => return Ok(topic),
        Change::ThreadOf { area, .. } => Some(*area),
        Change::MergeInto(into) => Some(*into),
        Change::MoveThread { to_topic, .. } => Some(*to_topic),
        Change::Rename(_) | Change::Kind(_) | Change::Archive | Change::Unarchive => None,
    };
    let touched: Vec<i64> = std::iter::once(topic.id).chain(target).collect();
    ensure_free(state, &touched).await?;
    Ok(topic)
}

pub(super) async fn free_topic(state: &AppState, topic_id: i64) -> ServiceResult<TopicRow> {
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    ensure_free(state, &[topic.id]).await?;
    Ok(topic)
}
