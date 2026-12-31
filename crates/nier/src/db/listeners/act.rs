use crate::db::{DbError, Pool, begin_write};
use serde::Serialize;
use sqlx::FromRow;

/// A signal as the command reads it.
#[derive(Clone, Debug, FromRow, Serialize)]
pub struct Given {
    pub id: i64,
    pub ts: i64,
    pub summary: String,
    pub body: Option<String>,
}

/// The listeners with a command to run, the one waiting longest first.
pub async fn ready(pool: &Pool) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT l.id FROM listener_signals s JOIN listeners l ON l.id = s.listener_id WHERE s.state = 'waiting' AND l.effect = 'command' AND l.held_by IS NULL AND l.off_by IS NULL GROUP BY l.id ORDER BY min(s.id)")
        .fetch_all(pool)
        .await
}

pub async fn last_waiting(pool: &Pool, listener_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT max(id) FROM listener_signals WHERE listener_id = ? AND state = 'waiting'").bind(listener_id).fetch_one(pool).await
}

/// Takes the signals of one run, oldest first: the oldest that waits, or all up to `kept`.
pub async fn claim(pool: &Pool, listener_id: i64, kept: i64) -> Result<Vec<Given>, DbError> {
    let mut rows: Vec<Given> = sqlx::query_as("UPDATE listener_signals SET state = 'running' WHERE listener_id = ?1 AND state = 'waiting' AND id <= max(?2, (SELECT min(id) FROM listener_signals WHERE listener_id = ?1 AND state = 'waiting')) AND EXISTS (SELECT 1 FROM listeners WHERE id = ?1 AND effect = 'command' AND held_by IS NULL AND off_by IS NULL) RETURNING id, ts, summary, body")
        .bind(listener_id)
        .bind(kept)
        .fetch_all(pool)
        .await?;
    rows.sort_unstable_by_key(|row| row.id);
    Ok(rows)
}

/// What became of one run.
pub struct Ran {
    /// done or failed
    pub state: &'static str,
    /// None when the command did not end by itself.
    pub exit_code: Option<i32>,
    pub result: String,
}

/// Writes the run on its signals and counts it; nothing is written for a listener removed meanwhile.
pub async fn finish(pool: &Pool, listener_id: i64, ids: &[i64], ran: &Ran, now: i64) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    sqlx::query("UPDATE listener_signals SET state = ?, exit_code = ?, result = ?, acted_at = ? WHERE state = 'running' AND id IN (SELECT value FROM json_each(?))")
        .bind(ran.state)
        .bind(ran.exit_code)
        .bind(&ran.result)
        .bind(now)
        .bind(serde_json::json!(ids).to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO listener_days (listener_id, day, runs) SELECT id, date(?, 'unixepoch', 'localtime'), 1 FROM listeners WHERE id = ? ON CONFLICT (listener_id, day) DO UPDATE SET runs = runs + 1").bind(now / 1000).bind(listener_id).execute(&mut *tx).await?;
    tx.commit().await
}
