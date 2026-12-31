mod deliver;
mod follow;
mod room;
mod start;
mod view;

pub use deliver::{deliver, message_of};
pub use room::{Memory, System, cap, check, used};
pub use start::start;
pub use view::{models, started, wait};

use crate::AppState;
use crate::db::agent_runs::{self as q, RunRow};
use crate::db::now_ms;
use crate::engine::multi::{run_id_of, run_name};
use crate::engine::{Access, EngineKind, FailKind, InputBox, WorkerHandle, from_app};
use crate::error::{ServiceError, ServiceResult};
use crate::services::message::validate_message;
use crate::util::said::shown;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub const INTERRUPTED: &str = shown!("interrupted, can be continued");
const TICK: Duration = Duration::from_secs(3);

pub struct Ask {
    pub title: String,
    pub task: String,
    pub engine: EngineKind,
    pub model: String,
    pub effort: Option<String>,
    pub access: Option<Access>,
    pub network: bool,
    pub folder: Option<String>,
    pub user_words: Option<String>,
}

#[derive(Debug)]
pub struct Started {
    pub id: i64,
    pub access: Access,
    pub network: bool,
    pub waits: Option<String>,
}

pub struct Shared {
    pub memory: Arc<dyn Memory>,
    pub linger: Duration,
    /// Held while a run is admitted or changes hands, so that two callers never count or start it twice.
    gate: tokio::sync::Mutex<()>,
    starting: Mutex<HashSet<i64>>,
    /// The message that continues a queued run; a restart loses it, and the run then fails.
    next: Mutex<HashMap<i64, String>>,
}

impl Shared {
    pub fn new(memory: Arc<dyn Memory>, linger: Duration) -> Self {
        Self { memory, linger, gate: Default::default(), starting: Default::default(), next: Default::default() }
    }

    /// Whether the run's engine is still being started: nothing can be said to it yet.
    pub fn is_starting(&self, id: i64) -> bool {
        self.starting().contains(&id)
    }

    fn starting(&self) -> MutexGuard<'_, HashSet<i64>> {
        self.starting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(&self) -> MutexGuard<'_, HashMap<i64, String>> {
        self.next.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new(Arc::new(System), Duration::from_secs(5))
    }
}

fn handle_of(run: &RunRow) -> WorkerHandle {
    WorkerHandle { name: run_name(&run.engine, run.id) }
}

/// A run of this conversation; another conversation's is not found.
async fn owned(state: &AppState, thread_id: i64, id: i64) -> ServiceResult<RunRow> {
    q::get(&state.pool, id).await?.filter(|r| r.thread_id == thread_id).ok_or(ServiceError::NotFound)
}

async fn stop_process(state: &AppState, handle: &WorkerHandle) {
    if state.engine.alive(handle).await
        && let Err(e) = state.engine.stop(handle).await
    {
        tracing::warn!(error = %e, worker = handle.name, "a sub-agent's process was not stopped");
    }
}

fn refused(text: String) -> ServiceError {
    ServiceError::Conflict(text)
}

/// Whether the agent of this conversation is given the sub-agent tools.
pub async fn offered(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    let asking = start::conversation(state, thread_id).await?;
    Ok(start::offered_in(state, &asking))
}

/// The agent stopped it itself, so nothing is sent back about it.
pub async fn stop_by_agent(state: &AppState, thread_id: i64, id: i64) -> ServiceResult<()> {
    stop(state, thread_id, id).await?;
    q::take_results(&state.pool, thread_id, Some(&[id]), now_ms()).await?;
    Ok(())
}

/// A message to a run at work, or a new turn for a finished one.
pub async fn send(state: &AppState, thread_id: i64, id: i64, text: &str) -> ServiceResult<()> {
    validate_message(text)?;
    let _gate = state.runs.gate.lock().await;
    let run = owned(state, thread_id, id).await?;
    let handle = handle_of(&run);
    match run.state.as_str() {
        "queued" => return Err(refused(format!("sub-agent {id} has not started yet"))),
        "running" if state.runs.is_starting(id) => return Err(refused(format!("sub-agent {id} is starting; try again in a moment"))),
        "running" => {}
        "done" if state.engine.alive(&handle).await => {
            start::still_allowed(state, &run).await?;
            q::to_state(&state.pool, id, &["done"], "running", None, now_ms()).await?;
        }
        _ => return again(state, &run, text).await,
    }
    if let Err(e) = state.engine.send(&handle, &from_app(text)).await {
        follow::fail(state, id, FailKind::Other, &e.to_string()).await;
        return Err(ServiceError::Internal(e.to_string()));
    }
    Ok(())
}

/// Puts a finished run back in the queue, to resume its engine's session with `text`; the gate is held.
async fn again(state: &AppState, run: &RunRow, text: &str) -> ServiceResult<()> {
    if run.session_id.is_none() {
        return Err(refused(format!("sub-agent {} has no session to continue", run.id)));
    }
    start::still_allowed(state, run).await?;
    stop_process(state, &handle_of(run)).await;
    state.runs.next().insert(run.id, text.to_string());
    q::to_state(&state.pool, run.id, &["done", "failed", "stopped"], "queued", None, now_ms()).await?;
    start::admit_queued(state).await
}

pub async fn stop(state: &AppState, thread_id: i64, id: i64) -> ServiceResult<()> {
    let _gate = state.runs.gate.lock().await;
    let run = owned(state, thread_id, id).await?;
    if !q::to_state(&state.pool, id, &["queued", "running"], "stopped", None, now_ms()).await? {
        let over = if run.state == "stopped" { "already stopped" } else { "already finished" };
        return Err(refused(over.into()));
    }
    state.runs.next().remove(&id);
    stop_process(state, &handle_of(&run)).await;
    Ok(())
}

/// One round of the watcher: fails the runs that can no longer answer, starts those that fit and sends the results due.
pub async fn tick(state: &AppState) {
    if let Err(e) = watch_once(state).await {
        tracing::warn!(error = %e, "sub-agents were not looked at");
    }
}

async fn watch_once(state: &AppState) -> ServiceResult<()> {
    for run in q::live(&state.pool).await? {
        if run.state != "running" || state.runs.is_starting(run.id) {
            continue;
        }
        let handle = handle_of(&run);
        if !state.engine.alive(&handle).await {
            follow::fail(state, run.id, FailKind::Interrupted, INTERRUPTED).await;
        } else if state.engine.input_box(&handle).await == InputBox::Dialog {
            follow::fail(state, run.id, FailKind::NeededAnswer, shown!("it needed an answer: a question was left on its screen")).await;
        }
    }
    {
        let _gate = state.runs.gate.lock().await;
        start::admit_queued(state).await?;
    }
    for thread_id in q::threads_owed(&state.pool).await? {
        if let Err(e) = deliver(state, thread_id).await {
            tracing::warn!(error = %e, thread_id, "sub-agent results were not sent; the next round tries again");
        }
    }
    Ok(())
}

pub fn spawn_watch(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK);
        loop {
            every.tick().await;
            tick(&state).await;
        }
    })
}

/// Follows again the runs that outlived Nier, and fails those that did not; before the sweeper's first round.
pub async fn rebuild(state: &AppState) -> ServiceResult<()> {
    for run in q::live(&state.pool).await? {
        let lost = if run.session_id.is_some() { INTERRUPTED } else { shown!("interrupted before its engine had a session") };
        let interrupted = Some(("interrupted", lost));
        match run.state.as_str() {
            "running" if state.engine.alive(&handle_of(&run)).await => {
                if let Err(e) = follow::again(state, &run).await {
                    tracing::warn!(error = %e, run = run.id, "a live sub-agent was not followed again");
                    follow::fail(state, run.id, FailKind::Interrupted, lost).await;
                }
            }
            "running" => follow::fail(state, run.id, FailKind::Interrupted, lost).await,
            _ if run.session_id.is_some() => {
                q::to_state(&state.pool, run.id, &["queued"], "failed", interrupted, now_ms()).await?;
            }
            _ => {}
        }
    }
    for name in state.engine.live_names().await {
        let Some(id) = run_id_of(&name) else { continue };
        let live = q::get(&state.pool, id).await?.is_some_and(|r| r.state == "running" || r.state == "queued");
        if !live {
            state.engine.kill(&name).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
        }
    }
    Ok(())
}
