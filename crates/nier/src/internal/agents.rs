use super::worker_of;
use crate::AppState;
use crate::engine::{Access, EngineKind};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_runs::{self, Ask};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/internal/agents/offered", get(offered))
        .route("/internal/agents/models", get(models))
        .route("/internal/agents/start", post(start))
        .route("/internal/agents/wait", post(wait))
        .route("/internal/agents/send", post(send))
        .route("/internal/agents/stop", post(stop))
}

/// The conversation of the calling agent, which must be given the sub-agent tools.
async fn caller(state: &AppState, headers: &HeaderMap) -> ServiceResult<i64> {
    let worker = worker_of(state, headers).await?;
    if !agent_runs::offered(state, worker.thread_id).await? {
        return Err(ServiceError::Forbidden("sub-agents are not offered in this conversation".into()));
    }
    Ok(worker.thread_id)
}

fn said(text: String) -> Json<Value> {
    Json(json!({"text": text}))
}

fn listed<T>(value: Option<T>, what: &str) -> ServiceResult<T> {
    value.ok_or_else(|| ServiceError::BadRequest(format!("{what} is required: agent_models lists them")))
}

async fn offered(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    Ok(Json(json!({"offered": agent_runs::offered(&state, worker.thread_id).await?})))
}

#[derive(Deserialize)]
struct ModelsQuery {
    engine: Option<String>,
}

async fn models(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<ModelsQuery>) -> ServiceResult<Json<Value>> {
    let thread_id = caller(&state, &headers).await?;
    Ok(said(agent_runs::models(&state, thread_id, q.engine.as_deref()).await?))
}

#[derive(Deserialize)]
struct StartIn {
    title: Option<String>,
    task: Option<String>,
    engine: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    access: Option<String>,
    #[serde(default)]
    network: bool,
    folder: Option<String>,
    user_words: Option<String>,
}

fn ask_of(body: StartIn) -> ServiceResult<Ask> {
    let engine = listed(body.engine, "engine")?;
    let engine = EngineKind::parse(&engine).ok_or_else(|| ServiceError::BadRequest(format!("{engine} is not an engine: agent_models lists them")))?;
    let model = listed(body.model, "model")?;
    let access = body.access.map(|a| Access::parse(&a).ok_or_else(|| ServiceError::BadRequest("access is read, work or full".into()))).transpose()?;
    let given = |value: Option<String>, what: &str| value.ok_or_else(|| ServiceError::BadRequest(format!("{what} is required")));
    Ok(Ask { title: given(body.title, "title")?, task: given(body.task, "task")?, engine, model, effort: body.effort, access, network: body.network, folder: body.folder, user_words: body.user_words })
}

async fn start(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<StartIn>) -> ServiceResult<Json<Value>> {
    let thread_id = caller(&state, &headers).await?;
    let started = agent_runs::start(&state, thread_id, ask_of(body)?).await?;
    Ok(said(agent_runs::started(&state, thread_id, &started).await?))
}

#[derive(Deserialize)]
struct WaitIn {
    ids: Option<Vec<i64>>,
    seconds: Option<u64>,
}

async fn wait(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<WaitIn>) -> ServiceResult<Json<Value>> {
    let thread_id = caller(&state, &headers).await?;
    Ok(said(agent_runs::wait(&state, thread_id, body.ids, body.seconds.unwrap_or(u64::MAX)).await?))
}

#[derive(Deserialize)]
struct SendIn {
    id: i64,
    text: String,
}

async fn send(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<SendIn>) -> ServiceResult<Json<Value>> {
    let thread_id = caller(&state, &headers).await?;
    agent_runs::send(&state, thread_id, body.id, &body.text).await?;
    Ok(said(format!("sent to sub-agent {}; its next result comes to you", body.id)))
}

#[derive(Deserialize)]
struct StopIn {
    id: i64,
}

async fn stop(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<StopIn>) -> ServiceResult<Json<Value>> {
    let thread_id = caller(&state, &headers).await?;
    agent_runs::stop_by_agent(&state, thread_id, body.id).await?;
    Ok(said(format!("sub-agent {} stopped", body.id)))
}
