use crate::AppState;
use crate::error::ServiceResult;
use crate::http::auth;
use crate::services::auth::{PHONE_COOKIE, PHONE_UNUSED_MS, Person};
use crate::services::phones::{self, PairView, PhoneRow};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct ConnectIn {
    pub code: String,
    pub name: String,
}

pub fn cookie(state: &AppState, key: String) -> Cookie<'static> {
    let secure = state.config.phone_address().is_some_and(|a| a.starts_with("https://"));
    Cookie::build((PHONE_COOKIE, key)).http_only(true).same_site(SameSite::Strict).secure(secure).path("/").max_age(time::Duration::milliseconds(PHONE_UNUSED_MS)).build()
}

#[utoipa::path(post, path = "/api/phones/pair", responses((status = 200, body = PairView), (status = 403, description = "not the computer's own key"), (status = 404, description = "phone access is off")))]
pub async fn pair(State(state): State<AppState>, Extension(person): Extension<Person>) -> ServiceResult<Json<PairView>> {
    phones::computer_only(&person)?;
    Ok(Json(phones::pair(&state)?))
}

#[utoipa::path(post, path = "/auth/phone", request_body = ConnectIn, responses((status = 204, description = "sets the phone cookie"), (status = 401, description = "bad, used or expired code"), (status = 403, description = "the caller cannot be a phone"), (status = 404, description = "phone access is off")))]
pub async fn connect(State(state): State<AppState>, headers: HeaderMap, jar: CookieJar, Json(body): Json<ConnectIn>) -> ServiceResult<(CookieJar, StatusCode)> {
    let key = phones::connect(&state, &body.code, &body.name, auth::device_of(&headers)).await?;
    Ok((jar.add(cookie(&state, key)), StatusCode::NO_CONTENT))
}

#[utoipa::path(get, path = "/api/phones", responses((status = 200, body = Vec<PhoneRow>), (status = 403, description = "not the computer's own key")))]
pub async fn list(State(state): State<AppState>, Extension(person): Extension<Person>) -> ServiceResult<Json<Vec<PhoneRow>>> {
    phones::computer_only(&person)?;
    Ok(Json(phones::list(&state).await?))
}

#[utoipa::path(delete, path = "/api/phones/{id}", params(("id" = i64, Path)), responses((status = 204, description = "removed, its open stream is closed"), (status = 403, description = "not the computer's own key"), (status = 404)))]
pub async fn remove(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>) -> ServiceResult<StatusCode> {
    phones::computer_only(&person)?;
    phones::remove(&state, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
