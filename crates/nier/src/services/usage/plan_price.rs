//! The plan price the person typed, and what 1% of a week costs from it.

use axum::http::StatusCode;
use crate::util::said::said;
use crate::db::plan_prices as q;
pub use crate::db::plan_prices::PlanPrice;
use crate::db::{Pool, now_ms};
use crate::engine::EngineKind;
use crate::error::{ServiceError, ServiceResult};

const ENGINES: [&str; 2] = ["claude", EngineKind::Codex.id()];
const CURRENCIES: [&str; 3] = ["€", "$", "£"];
const MAX_PRICE: f64 = 10_000.0;

pub async fn list(pool: &Pool) -> ServiceResult<Vec<PlanPrice>> {
    Ok(q::all(pool).await?)
}

pub struct Rate {
    pub per_pct: f64,
    pub currency: String,
}

/// A month's price spread over its weeks, 100% each: `price / (100 x days / 7)`, as for a metered account.
pub async fn rate(pool: &Pool, engine: &str, now: i64) -> ServiceResult<Option<Rate>> {
    let Some(plan) = q::get(pool, engine).await? else { return Ok(None) };
    let days = q::days_in_month(pool, now).await?;
    Ok(Some(Rate { per_pct: plan.price / (100.0 * days as f64 / 7.0), currency: plan.currency }))
}

/// `price` None deletes it.
pub async fn save(pool: &Pool, engine: &str, price: Option<f64>, currency: &str) -> ServiceResult<Vec<PlanPrice>> {
    if !ENGINES.contains(&engine) {
        return Err(ServiceError::NotFound);
    }
    if !CURRENCIES.contains(&currency) || price.is_some_and(|p| !(p > 0.0 && p <= MAX_PRICE)) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("a price is above 0 and at most {max_price}, in {currency}", max_price = MAX_PRICE, currency = CURRENCIES.join(", "))));
    }
    match price {
        Some(price) => q::set(pool, &PlanPrice { engine: engine.into(), price, currency: currency.into() }, now_ms()).await?,
        None => q::delete(pool, engine).await?,
    }
    Ok(q::all(pool).await?)
}
