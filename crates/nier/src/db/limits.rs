//! The last limits each engine gave: they cannot be asked again, so they outlive a restart.

use super::{DbError, Pool};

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

pub async fn save(pool: &Pool, engine: &str, window_key: &str, used_pct: f64, resets_at: Option<i64>, read_at: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO limit_readings (engine, window_key, used_pct, resets_at, read_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (engine, window_key) DO UPDATE SET used_pct = excluded.used_pct, resets_at = excluded.resets_at, read_at = excluded.read_at WHERE excluded.read_at >= limit_readings.read_at")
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
