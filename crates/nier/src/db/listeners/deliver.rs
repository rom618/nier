use crate::db::{DbError, Pool, begin_write};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct Signal {
    pub id: i64,
    /// Local time, to the minute.
    pub at: String,
    pub summary: String,
    pub body: Option<String>,
}

/// The listeners with a prompt to send, the one waiting longest first.
pub async fn ready(pool: &Pool) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT l.id FROM listener_signals s JOIN listeners l ON l.id = s.listener_id WHERE s.state = 'waiting' AND l.effect = 'prompt' AND l.held_by IS NULL AND l.off_by IS NULL GROUP BY l.id ORDER BY min(s.id)")
        .fetch_all(pool)
        .await
}

/// Takes all that waits, newest first, in one statement: two callers never get the same signal.
pub async fn claim(pool: &Pool, listener_id: i64) -> Result<Vec<Signal>, DbError> {
    let mut rows: Vec<Signal> = sqlx::query_as("UPDATE listener_signals SET state = 'sending' WHERE listener_id = ?1 AND state = 'waiting' AND EXISTS (SELECT 1 FROM listeners WHERE id = ?1 AND effect = 'prompt' AND held_by IS NULL AND off_by IS NULL) RETURNING id, strftime('%Y-%m-%d %H:%M', ts / 1000, 'unixepoch', 'localtime') AS at, summary, body")
        .bind(listener_id)
        .fetch_all(pool)
        .await?;
    rows.sort_unstable_by_key(|row| std::cmp::Reverse(row.id));
    Ok(rows)
}

fn list(ids: &[i64]) -> String {
    serde_json::json!(ids).to_string()
}

/// The claimed signals went in the message `event_id`, which also told of `told_lost` signals not kept.
pub async fn sent(pool: &Pool, listener_id: i64, ids: &[i64], event_id: i64, told_lost: i64, now: i64) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    sqlx::query("UPDATE listener_signals SET state = 'sent', event_id = ?, acted_at = ? WHERE state = 'sending' AND id IN (SELECT value FROM json_each(?))")
        .bind(event_id)
        .bind(now)
        .bind(list(ids))
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO listener_days (listener_id, day, prompts) VALUES (?, date(?, 'unixepoch', 'localtime'), 1) ON CONFLICT (listener_id, day) DO UPDATE SET prompts = prompts + 1").bind(listener_id).bind(now / 1000).execute(&mut *tx).await?;
    sqlx::query("UPDATE listeners SET lost = lost - ? WHERE id = ?").bind(told_lost).bind(listener_id).execute(&mut *tx).await?;
    tx.commit().await
}

/// Puts back what was claimed and not sent.
pub async fn release(pool: &Pool, ids: &[i64]) -> Result<(), DbError> {
    sqlx::query("UPDATE listener_signals SET state = 'waiting' WHERE state = 'sending' AND id IN (SELECT value FROM json_each(?))").bind(list(ids)).execute(pool).await?;
    Ok(())
}

/// What a stop left being sent or run may have gone: it is never sent or run again.
pub async fn settle(pool: &Pool) -> Result<(), DbError> {
    sqlx::query("UPDATE listener_signals SET state = 'unknown' WHERE state IN ('sending', 'running')").execute(pool).await?;
    Ok(())
}
