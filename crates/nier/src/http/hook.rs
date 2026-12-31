//! Webhooks, for any method: the callers are sites, not a signed-in person.
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::listeners::first_contact::Reply;
use crate::services::listeners::receive::{self, ListenerRow};
use crate::services::listeners::WEBHOOK_BODY_BYTES;
use axum::Router;
use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use futures_util::StreamExt;
use crate::util::said::shown;

pub fn routes() -> Router<AppState> {
    Router::new().route("/hook/{hook_id}", any(plain)).route("/hook/{hook_id}/{token}", any(with_token))
}

/// One answer for every address that leads to no listener.
pub async fn unknown() -> Response {
    ServiceError::NotFound.into_response()
}

async fn plain(State(state): State<AppState>, path: Result<Path<String>, PathRejection>, request: Request) -> Response {
    match path {
        Ok(Path(hook_id)) => handle(state, &hook_id, None, request).await,
        Err(_) => unknown().await,
    }
}

async fn with_token(State(state): State<AppState>, path: Result<Path<(String, String)>, PathRejection>, request: Request) -> Response {
    match path {
        Ok(Path((hook_id, token))) => handle(state, &hook_id, Some(&token), request).await,
        Err(_) => unknown().await,
    }
}

/// What went wrong is for the log, not for a caller from outside.
async fn handle(state: AppState, hook_id: &str, token: Option<&str>, request: Request) -> Response {
    answer(&state, hook_id, token, request).await.unwrap_or_else(|e| {
        tracing::error!(error = %e, "a webhook call was not taken");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

async fn answer(state: &AppState, hook_id: &str, token: Option<&str>, request: Request) -> ServiceResult<Response> {
    let Some(row) = receive::find(state, hook_id, token).await? else { return Ok(unknown().await) };
    let (parts, body) = request.into_parts();
    let shown = receive::shown(state, &row, &parts.headers)?;
    let Some(mut place) = receive::place(state, row.id, shown).await else {
        return refused(state, &row, StatusCode::SERVICE_UNAVAILABLE, shown!("Refused: too many calls at once")).await;
    };
    let body = match tokio::time::timeout(place.wait, read(body)).await {
        Ok(Ok(body)) => body,
        Ok(Err(StatusCode::PAYLOAD_TOO_LARGE)) => return refused(state, &row, StatusCode::PAYLOAD_TOO_LARGE, shown!("Refused: the body is over 5 MB")).await,
        Ok(Err(status)) => return refused(state, &row, status, shown!("Refused: the body was not received")).await,
        Err(_) => return refused(state, &row, StatusCode::REQUEST_TIMEOUT, shown!("Refused: the body took too long")).await,
    };
    place.read();
    // Turned off, or given a new secret, while the body came in: that counts.
    let Some(row) = receive::find(state, hook_id, token).await? else { return Ok(unknown().await) };
    let received = receive::Received { method: &parts.method, query: parts.uri.query().unwrap_or_default(), headers: &parts.headers, body: &body };
    Ok(response(receive::take(state, &row, received).await?))
}

async fn refused(state: &AppState, row: &ListenerRow, status: StatusCode, note: &str) -> ServiceResult<Response> {
    receive::note(state, row, note, false).await?;
    Ok(status.into_response())
}

async fn read(body: Body) -> Result<Vec<u8>, StatusCode> {
    let mut chunks = body.into_data_stream();
    let mut out = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        if out.len() + chunk.len() > WEBHOOK_BODY_BYTES {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn response(reply: Reply) -> Response {
    let mut response = match reply.body {
        body if body.is_empty() => reply.status.into_response(),
        body => (reply.status, body).into_response(),
    };
    for (name, value) in reply.headers {
        if let Ok(value) = value.parse() {
            response.headers_mut().insert(name, value);
        }
    }
    response
}
