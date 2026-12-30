//! The monthly price of a plan, as the person typed it: no engine gives it.

use super::{DbError, Pool};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct PlanPrice {
    pub engine: String,
    pub price: f64,
    pub currency: String,
}

pub async fn all(pool: &Pool) -> Result<Vec<PlanPrice>, DbError> {
    sqlx::query_as("SELECT engine, price, currency FROM plan_prices ORDER BY engine").fetch_all(pool).await
}

pub async fn get(pool: &Pool, engine: &str) -> Result<Option<PlanPrice>, DbError> {
    sqlx::query_as("SELECT engine, price, currency FROM plan_prices WHERE engine = ?").bind(engine).fetch_optional(pool).await
}

pub async fn set(pool: &Pool, price: &PlanPrice, now_ms: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO plan_prices (engine, price, currency, updated) VALUES (?, ?, ?, ?) ON CONFLICT (engine) DO UPDATE SET price = excluded.price, currency = excluded.currency, updated = excluded.updated")
        .bind(&price.engine)
        .bind(price.price)
        .bind(&price.currency)
        .bind(now_ms)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete(pool: &Pool, engine: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM plan_prices WHERE engine = ?").bind(engine).execute(pool).await?;
    Ok(())
}

pub async fn days_in_month(pool: &Pool, now_ms: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT CAST(strftime('%d', ?, 'unixepoch', 'localtime', 'start of month', '+1 month', '-1 day') AS INTEGER)").bind(now_ms / 1000).fetch_one(pool).await
}
