//! What an agent reads of the signals of its listeners.
use super::deliver::Signal;
use crate::db::{DbError, Pool, begin_write};

/// The waiting signals, oldest first, `most` at most.
pub async fn waiting(pool: &Pool, listener_id: i64, most: i64) -> Result<Vec<Signal>, DbError> {
    sqlx::query_as("SELECT id, strftime('%Y-%m-%d %H:%M', ts / 1000, 'unixepoch', 'localtime') AS at, summary, body FROM listener_signals WHERE listener_id = ? AND state = 'waiting' ORDER BY id LIMIT ?").bind(listener_id).bind(most).fetch_all(pool).await
}

pub async fn one(pool: &Pool, listener_id: i64, signal_id: i64) -> Result<Option<Signal>, DbError> {
    sqlx::query_as("SELECT id, strftime('%Y-%m-%d %H:%M', ts / 1000, 'unixepoch', 'localtime') AS at, summary, body FROM listener_signals WHERE listener_id = ? AND id = ?").bind(listener_id).bind(signal_id).fetch_optional(pool).await
}

/// Marks as read those of `ids` that still wait, and gives which; `told_lost` signals not kept were told with them.
pub async fn read(pool: &Pool, listener_id: i64, ids: &[i64], told_lost: i64, now: i64) -> Result<Vec<i64>, DbError> {
    let mut tx = begin_write(pool).await?;
    let marked: Vec<i64> = sqlx::query_scalar("UPDATE listener_signals SET state = 'read', acted_at = ? WHERE listener_id = ? AND state = 'waiting' AND id IN (SELECT value FROM json_each(?)) RETURNING id")
        .bind(now)
        .bind(listener_id)
        .bind(serde_json::json!(ids).to_string())
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query("UPDATE listeners SET lost = lost - ? WHERE id = ?").bind(told_lost).bind(listener_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(marked)
}
