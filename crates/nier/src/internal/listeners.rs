//! The routes of the listener tools: the listeners of the caller's conversation.
use super::worker_of;
use crate::AppState;
use crate::db::listeners::ListenerRow;
use crate::db::topics::{self as tq, ThreadRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::listeners::{agent, propose};
use crate::services::topic_roles;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/internal/listeners/list", get(list)).route("/internal/listeners/read", post(read)).route("/internal/listeners/set", post(set)).route("/internal/listeners/propose", post(ask))
}

type Answer = ServiceResult<(StatusCode, Json<Value>)>;

fn said(text: String) -> Answer {
    Ok((StatusCode::OK, Json(json!({"text": text}))))
}

fn missing(what: String) -> Answer {
    Ok((StatusCode::NOT_FOUND, Json(json!({"error": what}))))
}

fn no_listener(id: i64) -> Answer {
    missing(format!("no listener #{id} in this conversation: listener_list gives the ids"))
}

async fn caller(state: &AppState, headers: &HeaderMap) -> ServiceResult<ThreadRow> {
    let worker = worker_of(state, headers).await?;
    let thread = tq::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = tq::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    if topic.kind == "chat" || topic_roles::is_update(state, topic.id).await? {
        return Err(ServiceError::Forbidden("Chat and nier-update take no listener".into()));
    }
    Ok(thread)
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()))
}

/// The number at `key`, none when absent or null.
fn optional(body: &Value, key: &str) -> ServiceResult<Option<i64>> {
    body.get(key).filter(|v| !v.is_null()).map(|v| number(v).ok_or_else(|| ServiceError::BadRequest(format!("{key} must be a number")))).transpose()
}

fn id_in(body: &Value) -> ServiceResult<i64> {
    optional(body, "id")?.ok_or_else(|| ServiceError::BadRequest("id is required: listener_list gives the ids".into()))
}

async fn own(state: &AppState, thread: &ThreadRow, id: i64) -> ServiceResult<Option<ListenerRow>> {
    agent::own(state, thread.id, id).await
}

async fn list(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let thread = caller(&state, &headers).await?;
    said(agent::list(&state, thread.id).await?)
}

async fn read(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Answer {
    let thread = caller(&state, &headers).await?;
    let id = id_in(&body)?;
    let Some(row) = own(&state, &thread, id).await? else { return no_listener(id) };
    let Some(signal) = optional(&body, "signal")? else { return said(agent::read(&state, &row).await?) };
    match agent::read_one(&state, &row, signal).await? {
        Some(text) => said(text),
        None => missing(format!("listener #{id} has no signal #{signal}")),
    }
}

async fn set(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Answer {
    let thread = caller(&state, &headers).await?;
    let id = id_in(&body)?;
    let Some(row) = own(&state, &thread, id).await? else { return no_listener(id) };
    said(agent::set(&state, &row, body["to"].as_str().unwrap_or_default()).await?)
}

async fn ask(State(state): State<AppState>, headers: HeaderMap, Json(mut asked): Json<Map<String, Value>>) -> Answer {
    let thread = caller(&state, &headers).await?;
    let id = asked.remove("id").filter(|v| !v.is_null()).map(|v| number(&v).ok_or_else(|| ServiceError::BadRequest("id must be a number".into()))).transpose()?;
    let current = match id {
        Some(id) => match own(&state, &thread, id).await? {
            Some(row) => Some(row),
            None => return no_listener(id),
        },
        None => None,
    };
    let item = propose::ask(&state, &thread, &asked, current.as_ref()).await?;
    said(format!("Asked as item #{item}. Go on, or end your turn: the answer comes as a message."))
}
