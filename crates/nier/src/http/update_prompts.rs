use crate::AppState;
use crate::error::ServiceResult;
use crate::services::auth::Person;
use crate::services::phone_rights;
use crate::services::update_prompts::card::{self, UpdateChoice};
use crate::services::update_prompts::undo::{self, UpdateChange, UpdateUndoOut};
use crate::services::update_prompts::view::{self, UpdatePromptView, UpdateRow};
use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct UpdateAnswerIn {
    pub choice: UpdateChoice,
    /// What the person adds to the prompt: null leaves what is kept, "" clears it.
    pub words: Option<String>,
}

#[utoipa::path(get, path = "/api/update-prompts", responses((status = 200, body = Vec<UpdatePromptView>, description = "the cards, oldest first")))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<Vec<UpdatePromptView>>> {
    Ok(Json(view::list(&state).await?))
}

#[utoipa::path(get, path = "/api/update-prompts/{id}/rows", params(("id" = String, Path)), responses((status = 200, body = Vec<UpdateRow>), (status = 404), (status = 409, description = "this version no longer has the prompt")))]
pub async fn rows(State(state): State<AppState>, Path(id): Path<String>) -> ServiceResult<Json<Vec<UpdateRow>>> {
    Ok(Json(view::rows(&state, &id).await?))
}

#[utoipa::path(post, path = "/api/update-prompts/{id}/answer", params(("id" = String, Path)), request_body = UpdateAnswerIn, responses((status = 200, body = UpdatePromptView), (status = 400, description = "words over 2000 characters"), (status = 404), (status = 409, description = "not possible in this state")))]
pub async fn answer(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<String>, Json(body): Json<UpdateAnswerIn>) -> ServiceResult<Json<UpdatePromptView>> {
    phone_rights::words(&person, body.words.as_deref())?;
    card::answer(&state, &id, body.choice, body.words.as_deref()).await?;
    Ok(Json(view::one(&state, &id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateUndoIn {
    #[serde(default = "crate::http::agent::yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/update-prompts/{id}/changes", params(("id" = String, Path)), responses((status = 200, body = Vec<UpdateChange>, description = "what its runs changed, newest first"), (status = 404)))]
pub async fn changes(State(state): State<AppState>, Path(id): Path<String>) -> ServiceResult<Json<Vec<UpdateChange>>> {
    Ok(Json(undo::changes(&state, &id).await?))
}

#[utoipa::path(post, path = "/api/update-prompts/{id}/undo", params(("id" = String, Path)), request_body = UpdateUndoIn, responses((status = 200, body = UpdateUndoOut), (status = 404), (status = 409, description = "a run is open, or nothing to undo")))]
pub async fn undo_all(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<UpdateUndoIn>) -> ServiceResult<Json<UpdateUndoOut>> {
    Ok(Json(undo::undo(&state, &id, body.dry_run).await?))
}
