use crate::AppState;
use crate::http::phones;
use crate::services::auth::{PHONE_COOKIE, Person};
use crate::services::me::{self, MeView};
use axum::extract::State;
use axum::{Extension, Json};
use axum_extra::extract::cookie::CookieJar;

/// A phone's cookie is set again here, same key: an iPhone's Home Screen page keeps its own copy, so a new key would sign Safari or it out.
#[utoipa::path(get, path = "/api/me", responses((status = 200, body = MeView)))]
pub async fn get(State(state): State<AppState>, Extension(person): Extension<Person>, jar: CookieJar) -> (Option<CookieJar>, Json<MeView>) {
    let key = person.phone.and_then(|_| jar.get(PHONE_COOKIE));
    let cookie = key.map(|k| CookieJar::new().add(phones::cookie(&state, k.value().to_string())));
    (cookie, Json(me::view(&state.config, &person, state.snapshot.as_of())))
}
