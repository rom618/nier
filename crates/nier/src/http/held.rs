use crate::AppState;
use crate::error::ServiceResult;
use crate::services::auth::Person;
use crate::services::held::{self, HeldRow};
use crate::services::phone_rights;
use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde_json::{Value, json};

#[utoipa::path(get, path = "/api/threads/{id}/held", params(("id" = i64, Path)), responses((status = 200, body = Vec<HeldRow>), (status = 404)))]
pub async fn list(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<HeldRow>>> {
    Ok(Json(held::list(&state, id).await?))
}

#[utoipa::path(delete, path = "/api/threads/{id}/held/{held_id}", params(("id" = i64, Path), ("held_id" = i64, Path)), responses((status = 200, description = "{text}: the message is taken back and was never sent"), (status = 404), (status = 409, description = "already sent")))]
pub async fn take_back(State(state): State<AppState>, Path((id, held_id)): Path<(i64, i64)>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"text": held::take_back(&state, id, held_id).await?})))
}

#[utoipa::path(post, path = "/api/threads/{id}/held/send", params(("id" = i64, Path)), responses((status = 200, description = "{event_id}: every held message goes now as one message"), (status = 404), (status = 409, description = "nothing is queued")))]
pub async fn send(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>) -> ServiceResult<Json<Value>> {
    phone_rights::held_send(&state, &person, id).await?;
    Ok(Json(json!({"event_id": held::send_now(&state, id).await?.id})))
}
