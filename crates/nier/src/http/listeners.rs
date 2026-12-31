use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::http::hook_port::HookStatus;
use crate::services::auth::Person;
use crate::services::listeners::input::ListenerIn;
use crate::services::listeners::status::ListenerView;
use crate::services::listeners::secret::{self, SecretOut};
use crate::services::listeners::{self, Actor, SignalRow, Switch};
use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct ListenersOut {
    pub listeners: Vec<ListenerView>,
}

#[derive(Deserialize, ToSchema)]
pub struct SwitchIn {
    pub to: Switch,
}

#[derive(Deserialize)]
pub struct Page {
    pub before: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct SignalsOut {
    pub signals: Vec<SignalRow>,
}

#[derive(Deserialize, ToSchema)]
pub struct SecretIn {
    pub secret: String,
}

#[derive(Deserialize, ToSchema)]
pub struct HookAddressIn {
    pub url: String,
}

#[derive(Serialize, ToSchema)]
pub struct HookAddressOut {
    pub url: Option<String>,
    pub port: u16,
    /// The port of the whole app: a tunnel must never lead there.
    pub app_port: u16,
    /// closed, open or error
    pub status: String,
    pub error: Option<String>,
}

fn body<T>(body: Result<Json<T>, JsonRejection>) -> ServiceResult<T> {
    body.map(|Json(b)| b).map_err(|e| ServiceError::BadRequest(e.body_text()))
}

#[utoipa::path(get, path = "/api/topics/{id}/listeners", params(("id" = i64, Path)), responses((status = 200, body = ListenersOut), (status = 404)))]
pub async fn list(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ListenersOut>> {
    Ok(Json(ListenersOut { listeners: listeners::of_topic(&state, id).await? }))
}

#[utoipa::path(post, path = "/api/threads/{id}/listeners", params(("id" = i64, Path)), request_body = ListenerIn, responses((status = 200, body = ListenerView), (status = 400), (status = 404), (status = 409)))]
pub async fn create(State(state): State<AppState>, Path(id): Path<i64>, input: Result<Json<ListenerIn>, JsonRejection>) -> ServiceResult<Json<ListenerView>> {
    Ok(Json(listeners::create(&state, id, &body(input)?, Actor::Person).await?))
}

#[utoipa::path(put, path = "/api/listeners/{id}", params(("id" = i64, Path)), request_body = ListenerIn, responses((status = 200, body = ListenerView), (status = 400), (status = 404)))]
pub async fn update(State(state): State<AppState>, Path(id): Path<i64>, input: Result<Json<ListenerIn>, JsonRejection>) -> ServiceResult<Json<ListenerView>> {
    Ok(Json(listeners::update(&state, id, &body(input)?, Actor::Person).await?))
}

#[utoipa::path(post, path = "/api/listeners/{id}/state", params(("id" = i64, Path)), request_body = SwitchIn, responses((status = 200, body = ListenerView), (status = 400), (status = 404)))]
pub async fn switch(State(state): State<AppState>, Path(id): Path<i64>, input: Result<Json<SwitchIn>, JsonRejection>) -> ServiceResult<Json<ListenerView>> {
    Ok(Json(listeners::switch(&state, id, body(input)?.to, Actor::Person).await?))
}

#[utoipa::path(post, path = "/api/listeners/{id}/check", params(("id" = i64, Path)), responses((status = 200, body = ListenerView), (status = 404), (status = 409)))]
pub async fn check(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ListenerView>> {
    Ok(Json(listeners::check_now(&state, id).await?))
}

#[utoipa::path(get, path = "/api/listeners/{id}/signals", params(("id" = i64, Path), ("before" = Option<i64>, Query)), responses((status = 200, body = SignalsOut), (status = 404)))]
pub async fn signals(State(state): State<AppState>, Path(id): Path<i64>, Query(page): Query<Page>) -> ServiceResult<Json<SignalsOut>> {
    Ok(Json(SignalsOut { signals: listeners::signals(&state, id, page.before).await? }))
}

#[utoipa::path(delete, path = "/api/listeners/{id}", params(("id" = i64, Path)), responses((status = 204), (status = 404)))]
pub async fn remove(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<StatusCode> {
    listeners::remove(&state, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A read-only view must not get what lets a caller signal the listener.
#[utoipa::path(get, path = "/api/listeners/{id}/secret", params(("id" = i64, Path)), responses((status = 200, body = SecretOut), (status = 403), (status = 404), (status = 409)))]
pub async fn secret_show(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>) -> ServiceResult<Json<SecretOut>> {
    if person.read_only {
        return Err(ServiceError::Forbidden("this view is read-only".into()));
    }
    Ok(Json(secret::show(&state, id).await?))
}

#[utoipa::path(post, path = "/api/listeners/{id}/secret", params(("id" = i64, Path)), responses((status = 200, body = SecretOut), (status = 404), (status = 409)))]
pub async fn secret_new(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<SecretOut>> {
    Ok(Json(secret::renew(&state, id).await?))
}

/// Read by hand: a refused `Json` body is logged with what it holds, and here that is a secret.
#[utoipa::path(put, path = "/api/listeners/{id}/secret", params(("id" = i64, Path)), request_body = SecretIn, responses((status = 200, body = ListenerView), (status = 400), (status = 404), (status = 409)))]
pub async fn secret_paste(State(state): State<AppState>, Path(id): Path<i64>, sent: Bytes) -> ServiceResult<Json<ListenerView>> {
    let sent: SecretIn = serde_json::from_slice(&sent).map_err(|_| ServiceError::BadRequest(secret::PASTE_REFUSED.into()))?;
    Ok(Json(secret::paste(&state, id, &sent.secret).await?))
}

async fn address_now(state: &AppState) -> ServiceResult<Json<HookAddressOut>> {
    let (status, error) = match state.hook_port.status() {
        HookStatus::Closed => ("closed", None),
        HookStatus::Open => ("open", None),
        HookStatus::Error(e) => ("error", Some(e)),
    };
    let app_port = state.config.http_addr.rsplit(':').next().and_then(|port| port.parse().ok()).unwrap_or_default();
    Ok(Json(HookAddressOut { url: listeners::hook_address(state).await?, port: state.hook_port.port(), app_port, status: status.into(), error }))
}

#[utoipa::path(get, path = "/api/hook-address", responses((status = 200, body = HookAddressOut)))]
pub async fn address(State(state): State<AppState>) -> ServiceResult<Json<HookAddressOut>> {
    address_now(&state).await
}

#[utoipa::path(put, path = "/api/hook-address", request_body = HookAddressIn, responses((status = 200, body = HookAddressOut), (status = 400)))]
pub async fn address_set(State(state): State<AppState>, input: Result<Json<HookAddressIn>, JsonRejection>) -> ServiceResult<Json<HookAddressOut>> {
    listeners::set_hook_address(&state, &body(input)?.url).await?;
    state.hook_port.apply(&state).await;
    address_now(&state).await
}

#[utoipa::path(delete, path = "/api/hook-address", responses((status = 204)))]
pub async fn address_remove(State(state): State<AppState>) -> ServiceResult<StatusCode> {
    listeners::remove_hook_address(&state).await?;
    state.hook_port.apply(&state).await;
    Ok(StatusCode::NO_CONTENT)
}
