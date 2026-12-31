pub mod act;
pub mod agent;
pub mod body;
pub mod deliver;
pub mod first_contact;
pub mod input;
pub mod pasted;
pub mod processes;
pub mod propose;
pub mod receive;
pub mod secret;
pub mod status;
pub mod text;
pub mod verify;
pub mod watch;

use crate::AppState;
pub use crate::db::listeners::SignalRow;
use crate::db::listeners::{self as q, ListenerRow};
use crate::db::{now_ms, topics as tq};
use crate::error::{ServiceError, ServiceResult};
use crate::services::redact;
use crate::services::stream::StreamMsg;
use input::ListenerIn;
use serde::{Deserialize, Serialize};
use status::ListenerView;
use std::time::Duration;
use utoipa::ToSchema;
use crate::util::said::shown;

pub const TICK: Duration = Duration::from_secs(15);
pub const BODY_KEPT_CHARS: usize = 64_000;
pub const BODY_AFTER_USE_CHARS: usize = 4_000;
pub const ROWS_KEPT: i64 = 1_000;
pub const DAYS_KEPT: i64 = 30;
pub const WEBHOOK_BODY_BYTES: usize = 5 * 1024 * 1024;
pub const WEBHOOK_BODIES_AT_ONCE: usize = 8;
pub const WEBHOOK_BODY_WAIT: Duration = Duration::from_secs(10);
/// Under `WEBHOOK_BODY_WAIT`: a caller that waits for a slow one's place gets it.
pub const WEBHOOK_UNPROVEN_BODY_TIMEOUT: Duration = Duration::from_secs(8);
pub const WEBHOOK_UNPROVEN_PER_LISTENER: usize = 4;
pub const FIRST_CONTACT_BYTES: usize = 16 * 1024;
pub const CHECKS_AT_ONCE: usize = 4;
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub const FAILS_BEFORE_FAILING: i64 = 3;
pub const SIGNALS_PAGE: i64 = 50;

/// A size as a signal says it.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// Each step keeps what it holds in memory in its own file.
#[derive(Default)]
pub struct Shared {
    /// A signal was stored or a listener changed: the next tick runs now.
    pub notify: tokio::sync::Notify,
    pub watch: watch::State,
    pub deliver: deliver::State,
    pub act: act::State,
    pub receive: receive::State,
}

pub struct NewSignal {
    /// Only what a listener that does not give the text may show.
    pub summary: String,
    pub body: Option<String>,
    pub delivery: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    Person,
    Agent,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::Person => "person",
            Actor::Agent => "agent",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    On,
    Hold,
    Off,
}

pub async fn get(state: &AppState, id: i64) -> ServiceResult<ListenerRow> {
    q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)
}

pub async fn view(state: &AppState, id: i64) -> ServiceResult<ListenerView> {
    let row = get(state, id).await?;
    status::view(state, row).await
}

pub async fn of_topic(state: &AppState, topic_id: i64) -> ServiceResult<Vec<ListenerView>> {
    tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out = Vec::new();
    for row in q::of_topic(&state.pool, topic_id).await? {
        out.push(status::view(state, row).await?);
    }
    Ok(out)
}

/// Tells the windows to read the topic's listeners again, and runs a tick now.
pub async fn publish(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    if let Some(thread) = tq::get_thread(&state.pool, thread_id).await? {
        state.bus.send(StreamMsg::Listeners { topic_id: thread.topic_id });
    }
    state.listeners.notify.notify_one();
    Ok(())
}

/// The webhook port failed or opened again: what is shown of every webhook changed.
pub async fn port_changed(state: &AppState) {
    match q::webhook_topics(&state.pool).await {
        Ok(topics) => topics.into_iter().for_each(|topic_id| state.bus.send(StreamMsg::Listeners { topic_id })),
        Err(e) => tracing::warn!(error = %e, "the windows were not told of the webhook port"),
    }
}

fn hook_id() -> ServiceResult<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| ServiceError::Internal(e.to_string()))?;
    Ok(hex::encode(bytes))
}

pub async fn create(state: &AppState, thread_id: i64, input: &ListenerIn, made_by: Actor) -> ServiceResult<ListenerView> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if tq::get_topic(&state.pool, thread.topic_id).await?.is_none_or(|t| t.state != "active") {
        return Err(ServiceError::Conflict(shown!("this topic is not active").into()));
    }
    let input = input::check(state, input).await?;
    let now = now_ms();
    let webhook = input.source == "webhook";
    let hook = if webhook { Some(hook_id()?) } else { None };
    let id = q::insert(&state.pool, thread_id, &input.rule(), made_by.as_str(), hook.as_deref(), (!webhook).then_some(now), now).await?;
    publish(state, thread_id).await?;
    view(state, id).await
}

pub async fn update(state: &AppState, id: i64, input: &ListenerIn, made_by: Actor) -> ServiceResult<ListenerView> {
    let row = get(state, id).await?;
    let input = input::check(state, input).await?;
    let hook = if input.source == "webhook" { Some(hook_id()?) } else { None };
    if !q::update(&state.pool, id, &input.rule(), made_by.as_str(), hook.as_deref(), now_ms()).await? {
        return Err(ServiceError::NotFound);
    }
    if input.proof.as_deref() != Some("pasted") {
        pasted::forget(state, &row)?;
    }
    if input.source != row.source {
        receive::forget(state, id);
    }
    publish(state, row.thread_id).await?;
    view(state, id).await
}

/// Who may do what is the caller's to check.
pub async fn switch(state: &AppState, id: i64, to: Switch, by: Actor) -> ServiceResult<ListenerView> {
    let row = get(state, id).await?;
    if to == Switch::On && row.held_by.is_some() {
        act::resumed(state, id).await?;
    }
    match to {
        Switch::On => q::set_on(&state.pool, id, None, now_ms()).await?,
        Switch::Hold => q::set_on(&state.pool, id, Some(by.as_str()), now_ms()).await?,
        Switch::Off => q::set_off(&state.pool, id, by.as_str()).await?,
    }
    publish(state, row.thread_id).await?;
    view(state, id).await
}

pub async fn check_now(state: &AppState, id: i64) -> ServiceResult<ListenerView> {
    let row = get(state, id).await?;
    if row.source == "webhook" {
        return Err(ServiceError::Conflict(shown!("a webhook has nothing to check").into()));
    }
    if row.off_by.is_some() {
        return Err(ServiceError::Conflict(shown!("this listener is off").into()));
    }
    watch::check_now(state, &row).await?;
    view(state, id).await
}

pub async fn remove(state: &AppState, id: i64) -> ServiceResult<()> {
    let row = get(state, id).await?;
    pasted::forget(state, &row)?;
    q::delete(&state.pool, id).await?;
    act::stop(state, id);
    publish(state, row.thread_id).await
}

/// The signals, newest first, each text cut to what a history page shows.
pub async fn signals(state: &AppState, id: i64, before: Option<i64>) -> ServiceResult<Vec<SignalRow>> {
    get(state, id).await?;
    let mut rows = q::signals_before(&state.pool, id, before, SIGNALS_PAGE).await?;
    for row in &mut rows {
        row.body = row.body.take().map(|body| cut(body, BODY_AFTER_USE_CHARS));
    }
    Ok(rows)
}

fn cut(text: String, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\n[cut]", &text[..end]),
        None => text,
    }
}

/// Stores a signal of this listener; none when its delivery was stored already.
pub async fn record(state: &AppState, listener: &ListenerRow, signal: NewSignal) -> ServiceResult<Option<i64>> {
    let private = redact::live_paths(state).await;
    let body = signal.body.map(|body| cut(redact::redact("user_text", &body, &private).0, BODY_KEPT_CHARS));
    let id = q::record(&state.pool, listener.id, &signal.summary, body.as_deref(), signal.delivery.as_deref(), now_ms(), ROWS_KEPT).await?;
    if id.is_some() {
        publish(state, listener.thread_id).await?;
    }
    Ok(id)
}

pub async fn prune(state: &AppState, now: i64) -> ServiceResult<()> {
    const DAY_MS: i64 = 24 * 3600 * 1000;
    Ok(q::prune(&state.pool, now - DAY_MS, now - DAYS_KEPT * DAY_MS, BODY_AFTER_USE_CHARS as i64).await?)
}

pub async fn hook_address(state: &AppState) -> ServiceResult<Option<String>> {
    Ok(q::hook_address(&state.pool).await?)
}

pub async fn set_hook_address(state: &AppState, url: &str) -> ServiceResult<()> {
    let url = input::outside_address(url)?;
    Ok(q::set_hook_address(&state.pool, &url).await?)
}

pub async fn remove_hook_address(state: &AppState) -> ServiceResult<()> {
    Ok(q::delete_hook_address(&state.pool).await?)
}

async fn tick(state: &AppState, now: i64) {
    if let Err(e) = watch::tick(state, now).await {
        tracing::warn!(error = %e, "the listened files and commands were not checked");
    }
    if let Err(e) = deliver::tick(state, now).await {
        tracing::warn!(error = %e, "the signals were not sent");
    }
    if let Err(e) = act::tick(state, now).await {
        tracing::warn!(error = %e, "the listener commands were not run");
    }
}

pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if let Err(e) = processes::stop_left(&state).await {
            tracing::warn!(error = %e, "the commands left running were not stopped");
        }
        if let Err(e) = processes::clear_files(&state) {
            tracing::warn!(error = %e, "the files of the runs left over were not removed");
        }
        if let Err(e) = deliver::settle(&state).await {
            tracing::warn!(error = %e, "the signals left over were not settled");
        }
        loop {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = state.listeners.notify.notified() => {}
            }
            tick(&state, now_ms()).await;
        }
    })
}
