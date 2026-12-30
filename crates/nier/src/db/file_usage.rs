//! The tokens of the session files Nier does not hold as events: sub-agents and terminal sessions, per 10 minutes.

use super::{DbError, Pool, begin_write};

#[derive(Debug, sqlx::FromRow)]
pub struct Unread {
    pub id: i64,
    pub engine: String,
    pub path: String,
    pub usage_offset: i64,
    pub usage_last: String,
    pub usage_model: String,
}

#[derive(Debug, Default)]
pub struct Tokens {
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
}

pub async fn unread(pool: &Pool, since_ms: i64) -> Result<Vec<Unread>, DbError> {
    sqlx::query_as(
        "SELECT id, engine, path, usage_offset, usage_last, usage_model FROM transcripts \
         WHERE (agent_id <> '' OR origin = 'terminal') AND bytes <> usage_offset AND ended >= ? AND state <> 'private' AND path <> '' ORDER BY id",
    )
    .bind(since_ms)
    .fetch_all(pool)
    .await
}

/// Adds `rows`, keyed by the start of their 10 minutes and the model, and moves the file's read position with them.
pub async fn add(pool: &Pool, transcript_id: i64, rows: &[((i64, String), Tokens)], offset: i64, last: &str, model: &str) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    for ((slot, used), t) in rows {
        sqlx::query(
            "INSERT INTO file_usage (transcript_id, slot, model, input, cache_write, cache_read, output) VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (transcript_id, slot, model) DO UPDATE SET input = input + excluded.input, cache_write = cache_write + excluded.cache_write, cache_read = cache_read + excluded.cache_read, output = output + excluded.output",
        )
        .bind(transcript_id)
        .bind(slot)
        .bind(used)
        .bind(t.input)
        .bind(t.cache_write)
        .bind(t.cache_read)
        .bind(t.output)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE transcripts SET usage_offset = ?, usage_last = ?, usage_model = ? WHERE id = ?").bind(offset).bind(last).bind(model).bind(transcript_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn reset(pool: &Pool, transcript_id: i64) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    sqlx::query("DELETE FROM file_usage WHERE transcript_id = ?").bind(transcript_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE transcripts SET usage_offset = 0, usage_last = '', usage_model = '' WHERE id = ?").bind(transcript_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
