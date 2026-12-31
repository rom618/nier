use super::text;
use crate::AppState;
use crate::db::item_wake::local_label;
use crate::db::listeners::deliver::{self as q, Signal};
use crate::db::listeners::{self as lq, ListenerRow};
use crate::db::topics::{self as tq, ThreadRow};
use crate::error::ServiceResult;
use crate::services::ports::WorkerControl;
use crate::services::{item_alarm, warming};
use crate::util::sync::lock;

#[derive(Default)]
pub struct State;

/// Run once at start, for the signals a stop left on the way.
pub async fn settle(state: &AppState) -> ServiceResult<()> {
    Ok(q::settle(&state.pool).await?)
}

/// Sends what can be sent now; the rest waits for a later tick.
pub async fn tick(state: &AppState, now: i64) -> ServiceResult<()> {
    for id in q::ready(&state.pool).await? {
        send(state, id, now).await?;
    }
    Ok(())
}

/// Where a prompt of this conversation can go now. A paused one keeps its signals: they go nowhere else.
async fn free_thread(state: &AppState, thread_id: i64, now: i64) -> ServiceResult<Option<ThreadRow>> {
    let Some(own) = tq::get_thread(&state.pool, thread_id).await? else { return Ok(None) };
    if own.state == "paused" {
        return Ok(None);
    }
    let Some(target) = item_alarm::target_thread(state, own.topic_id, Some(own.id)).await? else { return Ok(None) };
    let failed = lock(&state.wake_failures).get(&target.id).is_some_and(|at| now - at < item_alarm::RETRY_MS);
    if failed || !warming::wake_allowed(state, &target.engine, now) || item_alarm::occupied(state, &target).await? {
        return Ok(None);
    }
    Ok(Some(target))
}

fn counted(n: i64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// `own` is whether it goes to the listener's own conversation, the only one its tools answer in.
async fn message(state: &AppState, listener: &ListenerRow, signals: &[Signal], own: bool, now: i64) -> ServiceResult<String> {
    let today = lq::counts(&state.pool, listener.id, now).await?;
    let agreed = local_label(&state.pool, listener.agreed_at).await?;
    let day = agreed.split(' ').next().unwrap_or_default();
    let set = if listener.made_by == "agent" { "What you proposed and the user accepted on" } else { "What the user set for it on" };
    let mut out = format!("Listener \"{}\" (#{}): {}. The user did not type this message.\n", text::clean_outside(&listener.name), listener.id, counted(signals.len() as i64, "signal"));
    out.push_str(&format!("{set} {day}:\n{}\n\nSignals, newest first:\n", text::clean_outside(&listener.effect_text)));
    out.push_str(&text::signals_text(signals, listener.with_text, text::TEXT_IN_ALL, own)?);
    if listener.lost > 0 {
        out.push_str(&format!("{} older not kept.\n", listener.lost));
    }
    let (signals, messages) = (counted(today.signals, "signal"), counted(today.prompts + 1, "message"));
    let tools = if own { " Too many? listener_propose changes what it listens to, listener_set holds it." } else { "" };
    out.push_str(&format!("\nToday: {signals}, {messages}.{tools}"));
    Ok(out)
}

/// A signal left `sending` by an error or a stop here is never sent again.
async fn send(state: &AppState, listener_id: i64, now: i64) -> ServiceResult<()> {
    let Some(listener) = lq::get(&state.pool, listener_id).await? else { return Ok(()) };
    let Some(thread) = free_thread(state, listener.thread_id, now).await? else { return Ok(()) };
    let signals = q::claim(&state.pool, listener.id).await?;
    if signals.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = signals.iter().map(|s| s.id).collect();
    let sent = async { state.send_from_app(thread.id, &message(state, &listener, &signals, thread.id == listener.thread_id, now).await?).await };
    match sent.await {
        Ok(event) => q::sent(&state.pool, listener.id, &ids, event.id, listener.lost, now).await?,
        Err(e) => {
            q::release(&state.pool, &ids).await?;
            lock(&state.wake_failures).insert(thread.id, now);
            tracing::warn!(error = %e, listener_id, thread_id = thread.id, "the signals of a listener were not sent; next try in an hour");
        }
    }
    super::publish(state, listener.thread_id).await
}
