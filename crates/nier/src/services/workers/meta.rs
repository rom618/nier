use crate::AppState;
use crate::services::stream::StreamMsg;
use super::*;

/// The figure the engine computes itself, applied like the events its transcript gives.
pub async fn context_reported(state: &AppState, running: &Running, window: i64, tokens: i64, percent: Option<f64>) {
    use crate::engine::{EngineEvent, EngineEventKind};
    for kind in [EngineEventKind::ContextWindow { tokens: window }, EngineEventKind::ContextUsed { tokens }, EngineEventKind::ContextPercent { percent }] {
        handle_event(state, running, EngineEvent::new(None, kind)).await;
    }
}

pub fn set_meta(state: &AppState, thread_id: i64, worker_id: i64, mut meta: crate::services::live::WorkerMeta, ttl_ms: Option<i64>, context_tokens: i64) {
    let Some(running) = state.workers.get(thread_id).filter(|r| r.worker_id == worker_id) else { return };
    let guards = crate::services::warming::guards_ok(state, crate::db::now_ms());
    let window_ms = crate::services::warming::allowed_window_ms(state, &running, context_tokens, ttl_ms, guards);
    meta.warm_unknown = crate::services::warming::warm_unknown(state, &running, context_tokens, ttl_ms, crate::db::now_ms());
    let changed = running.apply(WorkerEvent::MetaSet { meta, ttl_ms, window_ms }, crate::db::now_ms()).meta_changed;
    if let Some(meta) = changed {
        state.bus.send(StreamMsg::WorkerMeta { thread_id, meta });
    }
}

pub async fn refresh_cache_view(state: &AppState, running: &Running, guards: bool) {
    let ctx = crate::services::live::context_tokens(state, running).await;
    let window_ms = crate::services::warming::allowed_window_ms(state, running, ctx, None, guards);
    let warm_unknown = crate::services::warming::warm_unknown(state, running, ctx, None, crate::db::now_ms());
    let fx = running.apply(WorkerEvent::MetaRefresh { engine: &running.engine, window_ms, warm_unknown }, crate::db::now_ms());
    let meta = match fx.meta_changed {
        Some(meta) => meta,
        None if fx.need_estimate => crate::services::live::meta_of(state, running).await,
        None => return,
    };
    state.bus.send(StreamMsg::WorkerMeta { thread_id: running.thread_id, meta });
}

pub fn on_turn_end(state: &AppState, running: &Running) {
    let restart = running.apply(WorkerEvent::RestartTaken, crate::db::now_ms()).restart;
    if restart {
        crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Restart);
    }
    crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Flush);
    running.apply(WorkerEvent::TurnClosed, crate::db::now_ms());
}
