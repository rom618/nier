//! What an API key cost per 10 minutes, from the increases of the engine's own running figure per session.

use super::{DbError, Pool, begin_write};

const SLOT_MS: i64 = 600_000;
const KEEP_MS: i64 = 40 * 86_400_000;

#[derive(Debug, sqlx::FromRow)]
pub struct CostRow {
    pub slot: i64,
    pub topic: String,
    pub usd: f64,
}

/// `usd` is the session's whole cost as its status line says it now.
pub async fn add(pool: &Pool, thread_id: i64, session_id: &str, usd: f64, now_ms: i64) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    let last: Option<Option<f64>> = sqlx::query_scalar("SELECT usd FROM engine_cost_last WHERE session_id = ?").bind(session_id).fetch_optional(&mut *tx).await?;
    let increase = match last {
        None => usd,
        // A session that ran before Nier kept costs: its first figure is where it starts.
        Some(None) => 0.0,
        // Lower than before: the session was cleared and counts from zero again.
        Some(Some(last)) => if usd < last { usd } else { usd - last },
    };
    sqlx::query("INSERT INTO engine_cost_last (session_id, usd, at) VALUES (?, ?, ?) ON CONFLICT (session_id) DO UPDATE SET usd = excluded.usd, at = excluded.at").bind(session_id).bind(usd).bind(now_ms).execute(&mut *tx).await?;
    if increase > 0.0 {
        sqlx::query("INSERT INTO engine_costs (thread_id, session_id, slot, usd) VALUES (?, ?, ?, ?) ON CONFLICT (session_id, slot) DO UPDATE SET usd = usd + excluded.usd")
            .bind(thread_id)
            .bind(session_id)
            .bind(now_ms - now_ms % SLOT_MS)
            .bind(increase)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn since(pool: &Pool, since_ms: i64) -> Result<Vec<CostRow>, DbError> {
    sqlx::query_as("SELECT c.slot, tp.name AS topic, c.usd FROM engine_costs c JOIN threads th ON th.id = c.thread_id JOIN topics tp ON tp.id = th.topic_id WHERE c.slot >= ? ORDER BY c.slot").bind(since_ms).fetch_all(pool).await
}

pub async fn first_slot(pool: &Pool) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MIN(slot) FROM engine_costs").fetch_one(pool).await
}

pub async fn purge(pool: &Pool, now_ms: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM engine_costs WHERE slot < ?").bind(now_ms - KEEP_MS).execute(pool).await?;
    Ok(())
}
