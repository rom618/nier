use crate::AppState;
use crate::error::ServiceResult;
use crate::services::rules::{self, ToldRules};
use crate::services::rules_source;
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

#[derive(Deserialize, ToSchema)]
pub struct RepoIn {
    /// A git address or a folder.
    pub address: String,
}

#[utoipa::path(post, path = "/api/rules/repo", request_body = RepoIn, responses((status = 200, body = ToldRules, description = "the repository is plugged in, in place of the one before"), (status = 400, description = "it cannot be read, or a rules text is already set beside it; nothing changed")))]
pub async fn plug(State(state): State<AppState>, Json(body): Json<RepoIn>) -> ServiceResult<Json<ToldRules>> {
    rules_source::plug(&state, &body.address).await?;
    Ok(Json(rules::view(&state).await?))
}

#[utoipa::path(delete, path = "/api/rules/repo", responses((status = 200, body = ToldRules, description = "its rules leave new conversations; what was ticked is kept"), (status = 400, description = "set by the configuration")))]
pub async fn unplug(State(state): State<AppState>) -> ServiceResult<Json<ToldRules>> {
    rules_source::unplug(&state).await?;
    Ok(Json(rules::view(&state).await?))
}
