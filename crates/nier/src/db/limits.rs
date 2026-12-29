//! The last limits each engine gave: they cannot be asked again, so they outlive a restart.

use super::{DbError, Pool, begin_write};

#[derive(Debug, sqlx::FromRow)]
pub struct LimitRow {
    pub window_key: String,
    pub used_pct: f64,
    pub resets_at: Option<i64>,
    pub read_at: i64,
}

pub async fn read(pool: &Pool, engine: &str) -> Result<Vec<LimitRow>, DbError> {
    sqlx::query_as("SELECT window_key, used_pct, resets_at, read_at FROM limit_readings WHERE engine = ? ORDER BY resets_at").bind(engine).fetch_all(pool).await
}

/// A lower figure for the window already held is an idle conversation repeating an old one.
pub async fn save(pool: &Pool, engine: &str, window_key: &str, used_pct: f64, resets_at: Option<i64>, read_at: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO limit_readings (engine, window_key, used_pct, resets_at, read_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (engine, window_key) DO UPDATE SET used_pct = excluded.used_pct, resets_at = excluded.resets_at, read_at = excluded.read_at WHERE excluded.read_at >= limit_readings.read_at AND (excluded.resets_at IS NOT limit_readings.resets_at OR excluded.used_pct >= limit_readings.used_pct)")
        .bind(engine)
        .bind(window_key)
        .bind(used_pct)
        .bind(resets_at)
        .bind(read_at)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete(pool: &Pool, engine: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM limit_readings WHERE engine = ?").bind(engine).execute(pool).await?;
    Ok(())
}

/// The rises of each engine's weekly meter: a past reading cannot be asked again.
const WEEK_MS: i64 = 7 * 86_400_000;
const SLOT_MS: i64 = 600_000;
const KEEP_MS: i64 = 40 * 86_400_000;

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct StepRow {
    pub window_end: i64,
    pub used_pct: f64,
    pub at: i64,
    pub base: bool,
}

/// Keeps a reading of the week ending at `window_end`, when it is higher than the last one of that week.
pub async fn step(pool: &Pool, engine: &str, window_end: i64, used_pct: f64, at: i64) -> Result<(), DbError> {
    let end = (window_end + SLOT_MS / 2) / SLOT_MS * SLOT_MS;
    let mut tx = begin_write(pool).await?;
    let last: Option<f64> = sqlx::query_scalar("SELECT MAX(used_pct) FROM limit_steps WHERE engine = ? AND window_end = ?").bind(engine).bind(end).fetch_one(&mut *tx).await?;
    let base = match last {
        Some(last) if used_pct <= last => return Ok(()),
        Some(_) => false,
        None => {
            // A week that opens while another still runs is another sign-in or an early reset: what it already shows is not work seen here.
            let earlier: Option<i64> = sqlx::query_scalar("SELECT MAX(window_end) FROM limit_steps WHERE engine = ?").bind(engine).fetch_one(&mut *tx).await?;
            sqlx::query("DELETE FROM limit_steps WHERE at < ?").bind(at - KEEP_MS).execute(&mut *tx).await?;
            earlier.is_some_and(|earlier| earlier > end - WEEK_MS + SLOT_MS)
        }
    };
    sqlx::query("INSERT INTO limit_steps (engine, window_end, used_pct, at, base) VALUES (?, ?, ?, ?, ?)").bind(engine).bind(end).bind(used_pct).bind(at).bind(base).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// The steps of the weeks that end after `since_ms`, each week's oldest first.
pub async fn since(pool: &Pool, engine: &str, since_ms: i64) -> Result<Vec<StepRow>, DbError> {
    sqlx::query_as("SELECT window_end, used_pct, at, base FROM limit_steps WHERE engine = ? AND window_end > ? ORDER BY window_end, used_pct").bind(engine).bind(since_ms).fetch_all(pool).await
}

/// The start of the oldest week ever read.
pub async fn first_start(pool: &Pool, engine: &str) -> Result<Option<i64>, DbError> {
    let end: Option<i64> = sqlx::query_scalar("SELECT MIN(window_end) FROM limit_steps WHERE engine = ?").bind(engine).fetch_one(pool).await?;
    Ok(end.map(|end| end - WEEK_MS))
}
