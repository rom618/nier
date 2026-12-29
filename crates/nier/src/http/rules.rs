use crate::AppState;
use crate::error::ServiceResult;
use crate::services::rules::{self, ToldRules};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct ToldIn {
    pub on: bool,
}

#[utoipa::path(get, path = "/api/rules", responses((status = 200, body = ToldRules, description = "every rule agents are told, with its text and whether it is sent")))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<ToldRules>> {
    Ok(Json(rules::view(&state).await?))
}

#[utoipa::path(put, path = "/api/rules/{id}", params(("id" = String, Path)), request_body = ToldIn, responses((status = 200, body = ToldRules, description = "applies to new conversations, running ones go on"), (status = 404, description = "no rule of this name can be switched")))]
pub async fn save(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<ToldIn>) -> ServiceResult<Json<ToldRules>> {
    Ok(Json(rules::set(&state, &id, body.on).await?))
}
