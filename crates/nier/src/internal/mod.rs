mod agents;
mod capture;
mod listeners;
mod tasks;

use crate::AppState;
use crate::db::workers::{self as workers_q, WorkerRow};
use crate::error::{ServiceError, ServiceResult};
use crate::platform::ipc;
use crate::services::bugs::{self, BugKind};
use crate::services::usage::claude_limits;
use crate::services::update_prompts::limits::{self, Gate};
use crate::services::{buttons, conversation, pending, workers};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub const TOKEN_HEADER: &str = "x-nier-worker";

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/internal/button", post(button))
        .route("/internal/permission", post(permission))
        .route("/internal/history", get(history))
        .route("/internal/history/event", get(history_event))
        .route("/internal/search-all", get(search_all))
        .route("/internal/items", get(topic_items))
        .route("/internal/status", post(status))
        .route("/internal/api-address", post(api_address))
        .route("/internal/context", post(context))
        .route("/internal/topics", get(topic_list))
        .route("/internal/sent", get(sent))
        .route("/internal/message", post(message_topic))
        .merge(tasks::routes())
        .merge(capture::routes())
        .merge(agents::routes())
        .merge(listeners::routes())
        .with_state(state)
}

#[derive(Deserialize)]
struct MessageIn {
    topic: Option<Value>,
    slot: Option<i64>,
    thread: Option<i64>,
    text: String,
}

async fn message_topic(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<MessageIn>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    limits::tool(&state, worker.thread_id, None).await?;
    let topic = body.topic.as_ref().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
    let target = crate::services::topic_messages::Target { topic: topic.as_deref(), slot: body.slot, thread: body.thread };
    let sent = crate::services::topic_messages::send(&state, worker.thread_id, target, &body.text).await?;
    Ok(Json(json!(sent)))
}

async fn worker_of(state: &AppState, headers: &HeaderMap) -> ServiceResult<WorkerRow> {
    let token = headers.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()).ok_or(ServiceError::Unauthorized)?;
    workers_q::by_token_hash(&state.pool, &workers::token_hash(token)).await?.ok_or(ServiceError::Unauthorized)
}

#[derive(Deserialize)]
struct ButtonIn {
    verb: String,
    text: String,
    data: Option<Value>,
}

async fn button(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<ButtonIn>) -> ServiceResult<Json<Value>> {
    let worker = match worker_of(&state, &headers).await {
        Ok(w) => w,
        Err(e) => {
            bugs::report(&state, BugKind::ButtonFromUnknownWorker, None, "button pressed with an unknown worker token").await;
            return Err(e);
        }
    };
    limits::tool(&state, worker.thread_id, Some(&body.verb)).await?;
    Ok(Json(buttons::press(&state, &worker, &body.verb, &body.text, body.data).await?))
}

async fn permission(State(state): State<AppState>, headers: HeaderMap, Json(payload): Json<Value>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let decision = pending::hold_permission(&state, worker.thread_id, worker.id, payload).await?;
    Ok(Json(pending::decision_json(&decision)))
}

#[derive(Deserialize)]
struct HistoryQuery {
    q: String,
    limit: Option<i64>,
}

async fn history(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<HistoryQuery>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let hits = conversation::history_search(&state, &q.q, q.limit, thread.topic_id).await?;
    Ok(Json(json!({"hits": hits})))
}

async fn search_all(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<HistoryQuery>) -> ServiceResult<Json<Value>> {
    worker_of(&state, &headers).await?;
    Ok(Json(json!({"hits": conversation::search_all(&state, &q.q, q.limit).await?})))
}

#[derive(Deserialize)]
struct EventQuery {
    id: Option<i64>,
    /// Without an id: whose last answers, by id or name; this topic when none.
    topic: Option<String>,
}

async fn history_event(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<EventQuery>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    if let Some(id) = q.id {
        return Ok(Json(json!({"event": conversation::history_event(&state, id, thread.topic_id).await?})));
    }
    let owner = match q.topic.as_deref().map(|t| t.trim().trim_start_matches('#')) {
        None => thread.topic_id,
        Some(named) => match named.parse::<i64>() {
            Ok(id) => id,
            Err(_) => crate::db::topics::get_topic_by_name(&state.pool, named).await?.ok_or(ServiceError::NotFound)?.id,
        },
    };
    Ok(Json(json!({"events": conversation::last_answers(&state, owner, thread.topic_id).await?})))
}

#[derive(Deserialize)]
struct ApiAddressIn {
    address: String,
}

/// Every engine runs `nier mcp`; only Claude Code's own environment says where its requests go.
async fn api_address(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<ApiAddressIn>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    if worker.engine == crate::engine::EngineKind::ClaudeCode.id() {
        crate::services::cut_answer::remember_address(&state, worker.id, &body.address);
    }
    Ok(Json(json!({"ok": true})))
}

/// A sub-agent's status line is taken for its cost alone; false when the token is no sub-agent's.
async fn run_cost(state: &AppState, headers: &HeaderMap, usd: Option<f64>) -> ServiceResult<bool> {
    let Some(token) = headers.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()) else { return Ok(false) };
    let Some(run) = crate::db::agent_runs::by_token_hash(&state.pool, &workers::token_hash(token)).await? else { return Ok(false) };
    if let Some(usd) = usd {
        crate::services::usage::engine_cost::record(state, run.thread_id, run.session_id.as_deref(), usd, crate::db::now_ms()).await?;
    }
    Ok(true)
}

#[derive(Deserialize)]
struct StatusIn {
    #[serde(flatten)]
    meta: crate::services::live::WorkerMeta,
    cache_ttl_ms: Option<i64>,
    rate_limits: Option<Value>,
    #[serde(default)]
    answered: bool,
    cost_usd: Option<f64>,
}

async fn status(State(state): State<AppState>, headers: HeaderMap, Json(StatusIn { meta, cache_ttl_ms, rate_limits, answered, cost_usd }): Json<StatusIn>) -> ServiceResult<Json<Value>> {
    let worker = match worker_of(&state, &headers).await {
        Ok(worker) => worker,
        Err(refused) => return if run_cost(&state, &headers, cost_usd).await? { Ok(Json(json!({"ok": true}))) } else { Err(refused) },
    };
    if crate::engine::profile::usage_family(&worker.engine) == claude_limits::ENGINE {
        let now = crate::db::now_ms();
        let called = meta.cache_expires_at.zip(cache_ttl_ms).map_or(now, |(until, ttl)| (until - ttl).min(now));
        claude_limits::record(&state, rate_limits.as_ref(), answered, called).await?;
        if let Some(usd) = cost_usd {
            crate::services::usage::engine_cost::record(&state, worker.thread_id, worker.session_id.as_deref(), usd, now).await?;
        }
        let reported = rate_limits.map(serde_json::from_value::<crate::services::model::worker::RateLimits>).transpose().map_err(|_| ServiceError::BadRequest("rate_limits cannot be read".into()))?;
        if let Some(limits) = reported {
            crate::services::warming::note_reported_limits(&state, limits, called);
        }
    }
    let (meta, context) = match state.workers.get(worker.thread_id).filter(|r| r.worker_id == worker.id) {
        Some(running) => {
            let read = crate::services::live::main_context(&state, &running).await;
            (crate::services::live::with_context_read(meta, read.as_ref()), crate::services::live::tokens_of(&running, read.as_ref()))
        }
        None => (meta, 0),
    };
    workers::set_meta(&state, worker.thread_id, worker.id, meta, cache_ttl_ms, context);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ContextIn {
    tokens: Option<i64>,
    window: i64,
    percent: Option<f64>,
}

/// Not stored as a status: a stored one turns off Nier's own cache estimate.
async fn context(State(state): State<AppState>, headers: HeaderMap, body: Result<Json<ContextIn>, JsonRejection>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let said = body.ok().map(|Json(said)| said).filter(|c| c.window > 0 && c.tokens.is_none_or(|t| t >= 0) && c.percent.is_none_or(|p| p >= 0.0));
    let Some(said) = said else {
        tracing::warn!(target: "applog", component = "workers", thread = worker.thread_id, worker = worker.id, "context figure refused");
        return Err(ServiceError::BadRequest("not a context figure".into()));
    };
    let running = state.workers.get(worker.thread_id).filter(|r| r.worker_id == worker.id).ok_or(ServiceError::NotFound)?;
    let percent = said.percent.map(|p| (p * 10.0).round() / 10.0);
    workers::context_reported(&state, &running, said.window, said.tokens.unwrap_or(0), percent).await;
    Ok(Json(json!({"ok": true})))
}

async fn topic_list(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let gated = limits::gate_of_thread(&state, worker.thread_id).await? != Gate::Free;
    let slots: std::collections::HashMap<i64, i64> = crate::db::slots::all(&state.pool).await?.into_iter().filter_map(|(slot, topic, _)| topic.map(|t| (t, slot))).collect();
    let mut listed = crate::services::topics::chat_topic_list(&state, 200).await?;
    listed.retain(|t| !gated || !t.private);
    let added = crate::services::topics::glances(&state, &listed).await?;
    let list: Vec<Value> = listed.into_iter().zip(added).map(|(t, (threads, stands))| json!({"id": t.id, "name": t.name, "kind": t.kind, "goal": t.goal, "last_active": t.updated, "slot": slots.get(&t.id), "threads": threads, "state": stands})).collect();
    Ok(Json(json!({"topics": list})))
}

async fn sent(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = crate::db::topics::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    if topic.kind != crate::services::topics::TopicKind::Chat.as_str() {
        return Err(ServiceError::Forbidden("only Chat sends by route cards".into()));
    }
    Ok(Json(json!({"sent": crate::services::dispatches::lines(&state).await?})))
}

async fn topic_items(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Json(json!({"items": crate::services::items::open_todo(&state, thread.topic_id).await?})))
}

pub async fn serve(state: AppState) -> anyhow::Result<()> {
    let path = state.config.socket_path.clone();
    serve_at(state, &path).await
}

pub async fn serve_at(state: AppState, path: &Path) -> anyhow::Result<()> {
    let listener = ipc::bind(path)?;
    axum::serve(listener, router(state)).await?;
    Ok(())
}
