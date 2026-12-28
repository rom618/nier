use crate::AppState;
use crate::error::ServiceResult;
use crate::services::options::{self, OptionsView};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct OptionIn {
    pub ticked: Option<bool>,
}

#[utoipa::path(get, path = "/api/options", responses((status = 200, body = OptionsView, description = "the optional parts of Nier, each with its saved choice, else what this computer does")))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<OptionsView>> {
    Ok(Json(options::view(&state).await?))
}

#[utoipa::path(put, path = "/api/options/{id}", params(("id" = String, Path)), request_body = OptionIn, responses((status = 200, body = OptionsView, description = "the option is marked as shown; without ticked, its choice stays as it was"), (status = 400, description = "ticked, but it cannot run here"), (status = 404)))]
pub async fn save(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<OptionIn>) -> ServiceResult<Json<OptionsView>> {
    Ok(Json(options::save(&state, &id, body.ticked).await?))
}
