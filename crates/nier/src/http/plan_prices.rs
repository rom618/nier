use crate::AppState;
use crate::error::ServiceResult;
use crate::services::usage::plan_price::{self, PlanPrice};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct PlanPriceIn {
    pub price: Option<f64>,
    pub currency: String,
}

#[utoipa::path(get, path = "/api/plan-prices", responses((status = 200, body = Vec<PlanPrice>, description = "the monthly price typed for each engine's plan")))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<Vec<PlanPrice>>> {
    Ok(Json(plan_price::list(&state.pool).await?))
}

#[utoipa::path(put, path = "/api/plan-prices/{engine}", params(("engine" = String, Path)), request_body = PlanPriceIn, responses((status = 200, body = Vec<PlanPrice>, description = "a null price deletes it"), (status = 400, description = "a price of 0 or less or above 10000, or another currency"), (status = 404, description = "an engine without a plan")))]
pub async fn save(State(state): State<AppState>, Path(engine): Path<String>, Json(body): Json<PlanPriceIn>) -> ServiceResult<Json<Vec<PlanPrice>>> {
    Ok(Json(plan_price::save(&state.pool, &engine, body.price, &body.currency).await?))
}
