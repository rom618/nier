use crate::AppState;
use crate::db::{events as events_q, pending as pending_q, topics::ThreadRow};
use crate::error::ServiceResult;
use std::collections::BTreeMap;

pub async fn thread_live(state: &AppState, thread: &ThreadRow) -> ServiceResult<&'static str> {
    match thread.state.as_str() {
        "done" => return Ok("done"),
        "paused" => return Ok("paused"),
        _ => {}
    }
    if pending_q::count_open_for_thread(&state.pool, thread.id).await? > 0 || crate::services::items::blocking_open(state, thread.id).await? {
        return Ok("blocked_on_you");
    }
    if state.workers.get(thread.id).is_some_and(|r| r.read(|s| s.working)) {
        return Ok("working");
    }
    if events_q::last_text_kind(&state.pool, thread.id).await?.as_deref() == Some("assistant_text") {
        return Ok("your_turn");
    }
    Ok("idle")
}

pub use crate::services::model::worker::{WorkerMeta, WorkerSnapshot};

pub fn estimate_meta(engine: &str, model: &str, effort: &str, ctx_used: i64, ctx_window: Option<i64>, ctx_pct: Option<f64>) -> WorkerMeta {
    let ctx_size = ctx_window.unwrap_or_else(|| crate::engine::context_window(engine, model));
    WorkerMeta {
        model_id: model.to_string(),
        model_name: model.to_string(),
        effort: effort.to_string(),
        ctx_used,
        ctx_size,
        ctx_pct: ctx_pct.filter(|_| ctx_used > 0),
        cache_warm: false,
        cache_expires_at: None,
        cache_until: None,
        warm_until: None,
        warm_unknown: false,
        source: "estimate".into(),
    }
}

pub async fn main_context(state: &AppState, running: &crate::services::workers::Running) -> Option<crate::engine::ContextRead> {
    if !crate::engine::profile_of(&running.engine).is_some_and(|p| p.reads_context) {
        return None;
    }
    let thread = crate::db::topics::get_thread(&state.pool, running.thread_id).await.ok()??;
    let topic = crate::db::topics::get_topic(&state.pool, thread.topic_id).await.ok()??;
    state.engine.context(&running.handle, std::path::Path::new(&topic.folder)).await
}

pub fn tokens_of(running: &crate::services::workers::Running, read: Option<&crate::engine::ContextRead>) -> i64 {
    match read {
        Some(read) => read.tokens,
        None => running.read(|s| s.context_tokens),
    }
}

pub async fn context_tokens(state: &AppState, running: &crate::services::workers::Running) -> i64 {
    tokens_of(running, main_context(state, running).await.as_ref())
}

/// The engine's percentage follows a newer token count in proportion; a read of 0 (just summarized) makes it unknown.
pub fn with_context_read(mut meta: WorkerMeta, read: Option<&crate::engine::ContextRead>) -> WorkerMeta {
    let Some(read) = read else { return meta };
    if read.tokens != meta.ctx_used {
        meta.ctx_pct = meta.ctx_pct.filter(|_| read.tokens > 0 && meta.ctx_used > 0).map(|pct| (pct * read.tokens as f64 / meta.ctx_used as f64).round());
        meta.ctx_used = read.tokens;
    }
    meta
}

pub async fn meta_of(state: &AppState, running: &crate::services::workers::Running) -> WorkerMeta {
    let (known, last_model, ctx, ctx_window, ctx_pct) = running.read(|s| (s.meta.clone(), s.last_model.clone(), s.context_tokens, s.ctx_window, s.ctx_pct));
    if let Some(m) = known {
        return with_context_read(m, main_context(state, running).await.as_ref());
    }
    let read = main_context(state, running).await;
    let (last_model, ctx) = match read {
        Some(r) => (Some(r.model).filter(|m| !m.is_empty()).or(last_model), r.tokens),
        None => (last_model, ctx),
    };
    let (mut model, mut effort) = (state.config.default_model.clone(), state.config.default_effort.clone());
    if let Ok(Some(thread)) = crate::db::topics::get_thread(&state.pool, running.thread_id).await {
        model = crate::services::worker_spec::effective_model(state, &thread).unwrap_or_default();
        effort = crate::services::worker_spec::effective_effort(state, &thread).unwrap_or_default();
    }
    let model = match last_model {
        Some(id) if model.contains("[1m]") && !id.contains("[1m]") => format!("{id}[1m]"),
        Some(id) => id,
        None => model,
    };
    let mut meta = estimate_meta(&running.engine, &model, &effort, ctx, ctx_window, ctx_pct);
    // Codex, agy and pi report nothing about their cache, so nothing is said of it.
    if crate::services::workers::can(state, running, "warming") {
        let guards = crate::services::warming::guards_ok(state, crate::db::now_ms());
        let window_ms = crate::services::warming::allowed_window_ms(state, running, ctx, None, guards);
        meta.warm_unknown = crate::services::warming::warm_unknown(state, running, ctx, None, crate::db::now_ms());
        running.apply(crate::services::workers::WorkerEvent::EstimateCache { meta: &mut meta, window_ms }, crate::db::now_ms());
    }
    meta
}

pub async fn snapshot_of(state: &AppState, running: &crate::services::workers::Running) -> ServiceResult<WorkerSnapshot> {
    let label = running.read(crate::services::workers::label);
    let turn = events_q::unread_reply(&state.pool, running.thread_id).await?;
    let meta = meta_of(state, running).await;
    let bg = match crate::services::subagents::list(state, running.thread_id).await {
        Ok(list) => list.iter().filter(|a| a.background && a.state == "running").count() as u32,
        Err(crate::error::ServiceError::NotFound) => 0,
        Err(e) => return Err(e),
    };
    Ok(WorkerSnapshot { state: label.into(), turn, meta, hold: crate::services::held::engine_holds(state, &running.engine), bg })
}

pub async fn snapshot(state: &AppState) -> ServiceResult<BTreeMap<i64, WorkerSnapshot>> {
    let mut out = BTreeMap::new();
    for running in state.workers.all() {
        out.insert(running.thread_id, snapshot_of(state, &running).await?);
    }
    Ok(out)
}
