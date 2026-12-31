use super::{Ask, Started, follow, handle_of, room, run_name};
use crate::AppState;
use crate::db::agent_runs::{self as q, NewRun, RunRow};
use crate::db::{now_ms, topics as topics_q};
use crate::engine::limits::{CANNOT_GIVE, Parent, ceiling, unlimited};
use crate::engine::profile::probe::EngineState;
use crate::engine::profile::{family_of, profile};
use crate::engine::{Access, EngineError, EngineKind, FailKind, Limits, Resume, WorkerSpec, fail_kind_of_start, from_app, is_app_message};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_rules::{Need, allowed, need, said};
use crate::services::message::validate_message;
use crate::services::topic_files::{Areas, ensure_layout};
use crate::services::worker_spec::{Notice, effective_model, worker_mode, worker_rules};
use crate::services::models::Take;
use crate::services::{folder_trust, models, perm_rules, topic_ops};
use serde_json::Value;
use std::path::PathBuf;

/// The conversation that asks, under the engine its agent runs on now.
pub(super) struct Conversation {
    pub thread: topics_q::ThreadRow,
    pub topic: topics_q::TopicRow,
    pub engine: String,
}

pub(super) async fn conversation(state: &AppState, thread_id: i64) -> ServiceResult<Conversation> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let engine = state.workers.get(thread_id).map_or_else(|| thread.engine.clone(), |r| r.engine.clone());
    Ok(Conversation { thread, topic, engine })
}

/// Whether the agent of this conversation may start sub-agents; Chat must not act.
pub(super) fn offered_in(state: &AppState, asking: &Conversation) -> bool {
    asking.topic.kind != "chat" && EngineKind::parse(&asking.engine).is_some_and(|k| state.agent_rules.offer.contains(&k))
}

fn parent_of(state: &AppState, asking: &Conversation) -> Parent {
    match worker_mode(state, &asking.topic, &asking.engine) {
        (_, Notice::Unchecked) => Parent::Unchecked,
        (_, Notice::AutoOff) | ("auto", Notice::None) => Parent::Auto,
        ("plan", Notice::None) => Parent::Plan,
        (_, Notice::None) => Parent::Asking,
    }
}

pub(super) async fn highest(state: &AppState, asking: &Conversation, child: EngineKind) -> ServiceResult<Access> {
    let managed = child == EngineKind::Codex && models::full_only(state, child).await;
    ceiling(parent_of(state, asking), child, managed).map_err(ServiceError::Conflict)
}

async fn ready(state: &AppState, engine: EngineKind) -> ServiceResult<()> {
    let label = profile(engine).label;
    match models::state(state, engine, Take::GoodOnly).await {
        EngineState::NotInstalled => Err(ServiceError::Conflict(format!("{label} is not installed on this computer."))),
        EngineState::SignedOut { how } => Err(ServiceError::Conflict(format!("{label} is signed out. The person must sign in: `{how}`."))),
        EngineState::Ready | EngineState::Unknown { .. } => Ok(()),
    }
}

async fn known_model(state: &AppState, engine: EngineKind, model: &str, effort: Option<&str>) -> ServiceResult<()> {
    let label = profile(engine).label;
    let list = models::list_to_start(state, engine).await.map_err(ServiceError::Conflict)?;
    let full_claude_id = engine == EngineKind::ClaudeCode && family_of(model) == "claude" && topic_ops::valid_model(model);
    if !full_claude_id && !list.iter().any(|m| m.id == model) {
        let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        return Err(ServiceError::BadRequest(format!("{model} is not in {label}'s list: {}", ids.join(", "))));
    }
    let efforts = profile(engine).efforts;
    match effort {
        Some(e) if !efforts.contains(&e) => Err(ServiceError::BadRequest(format!("{e} is not an effort of {label}: {}", efforts.join(", ")))),
        _ => Ok(()),
    }
}

/// Why a level is missing where an engine only runs with its administrator's profile.
pub(super) fn managed_only(label: &str, only: &str, highest: Access) -> String {
    let cannot = if highest == Access::Full { "" } else { CANNOT_GIVE };
    format!("{label} on this computer only runs with its managed profile: {only}{cannot}")
}

fn rights(state: &AppState, ask: &Ask, highest: Access, full_only: bool) -> ServiceResult<(Access, bool)> {
    let access = ask.access.unwrap_or(highest);
    let label = profile(ask.engine).label;
    if access != Access::Full && let Some(why) = unlimited(ask.engine) {
        return Err(ServiceError::Conflict(why));
    }
    if full_only && access != Access::Full {
        return Err(ServiceError::Conflict(managed_only(label, "ask for full", highest)));
    }
    if access > highest {
        return Err(ServiceError::Conflict(format!("access {} is above what this conversation can give a {label} sub-agent: {}", access.as_str(), highest.as_str())));
    }
    if access == Access::Work && matches!(ask.engine, EngineKind::ClaudeCode | EngineKind::Pi) {
        return Err(ServiceError::Conflict(format!("{label} has no work level: ask for read or full")));
    }
    // pi's reading tools reach no network.
    if ask.network && access != Access::Full && ask.engine == EngineKind::Pi {
        return Err(ServiceError::Conflict(format!("A {label} sub-agent below full has no network: ask for full")));
    }
    if ask.network && access != Access::Full && !state.agent_rules.network {
        return Err(ServiceError::Conflict("The settings do not allow network for sub-agents.".into()));
    }
    Ok((access, ask.network || access == Access::Full))
}

async fn folder(state: &AppState, asking: &Conversation, engine: EngineKind, asked: Option<&str>) -> ServiceResult<PathBuf> {
    let areas = Areas::of(&state.config, asking.topic.id, &asking.topic.folder);
    ensure_layout(&areas).map_err(|e| ServiceError::Internal(format!("the topic folders were not made: {e}")))?;
    let Some(asked) = asked else { return Ok(areas.folder) };
    let unreadable = |e: std::io::Error| ServiceError::BadRequest(format!("folder {asked}: {e}"));
    let real = std::fs::canonicalize(areas.folder.join(asked)).map_err(unreadable)?;
    let repos = folder_trust::repos_for_worker(state, engine.id()).await;
    let topic = std::fs::canonicalize(&areas.folder).map_err(unreadable)?;
    let others = [Some(areas.scratch), repos].into_iter().flatten().filter_map(|a| std::fs::canonicalize(a).ok());
    if !real.is_dir() || !(real.starts_with(&topic) || others.into_iter().any(|a| real.starts_with(a))) {
        return Err(ServiceError::BadRequest(format!("folder {asked} is outside the topic folder, its scratch folder and the shared repos")));
    }
    Ok(if real == topic { areas.folder } else { real })
}

/// What the person typed in this conversation: their messages and their answers to forms.
async fn typed(state: &AppState, thread_id: i64) -> ServiceResult<Vec<String>> {
    let read = |json: &str| serde_json::from_str::<Value>(json).map_err(|e| ServiceError::Internal(format!("a stored message is not readable: {e}")));
    let mut words = Vec::new();
    for body in q::user_bodies(&state.pool, thread_id).await? {
        let body = read(&body)?;
        if !is_app_message(&body) {
            words.extend(body["text"].as_str().map(str::to_string));
        }
    }
    for answer in q::form_answers(&state.pool, thread_id).await? {
        let answer = read(&answer)?;
        let picked = answer["answers"].as_object().into_iter().flat_map(|a| a.values());
        words.extend([&answer["choice"], &answer["text"]].into_iter().chain(picked).filter_map(Value::as_str).map(str::to_string));
    }
    Ok(words)
}

/// The conversation's model and the families the person already agreed to in it.
pub(super) async fn agreed_so_far(state: &AppState, asking: &Conversation) -> ServiceResult<(String, Vec<String>)> {
    let seen = state.workers.get(asking.thread.id).and_then(|r| r.read(|s| s.last_model.clone()));
    let parent = seen.or_else(|| effective_model(state, &asking.thread)).unwrap_or_default();
    let earlier = q::of_thread(&state.pool, asking.thread.id).await?;
    let agreed = earlier.iter().filter(|r| r.agreed_words.is_some()).map(|r| family_of(&r.model).to_string()).collect();
    Ok((parent, agreed))
}

/// The words the person agreed with, when the rules want an agreement for this model.
async fn agreement(state: &AppState, asking: &Conversation, ask: &Ask) -> ServiceResult<Option<String>> {
    let thread_id = asking.thread.id;
    let (parent, agreed) = agreed_so_far(state, asking).await?;
    let Need::Agreement { family } = need(&state.agent_rules, &parent, ask.engine, &ask.model, &agreed) else { return Ok(None) };
    let Some(words) = &ask.user_words else {
        return Err(ServiceError::Conflict(format!("The person has not agreed to a {family} model in this conversation. Ask them, then call agent_start again with their answer, word for word, in user_words.")));
    };
    if !said(words, &typed(state, thread_id).await?) {
        return Err(ServiceError::Conflict("user_words is not in anything the person typed in this conversation: quote their words exactly.".into()));
    }
    Ok(Some(words.clone()))
}

pub async fn start(state: &AppState, thread_id: i64, ask: Ask) -> ServiceResult<Started> {
    let asking = conversation(state, thread_id).await?;
    if !offered_in(state, &asking) {
        return Err(ServiceError::Forbidden("sub-agents are not offered in this conversation".into()));
    }
    let title = ask.title.trim().to_string();
    if title.is_empty() {
        return Err(ServiceError::BadRequest("title is empty".into()));
    }
    validate_message(&ask.task)?;
    let highest = highest(state, &asking, ask.engine).await?;
    allowed(&state.agent_rules, ask.engine, &ask.model).map_err(ServiceError::Conflict)?;
    ready(state, ask.engine).await?;
    known_model(state, ask.engine, &ask.model, ask.effort.as_deref()).await?;
    let (access, network) = rights(state, &ask, highest, models::full_only(state, ask.engine).await)?;
    let cwd = folder(state, &asking, ask.engine, ask.folder.as_deref()).await?;
    let agreed_words = agreement(state, &asking, &ask).await?;
    let run = NewRun {
        thread_id,
        parent_run: None,
        depth: 1,
        engine: ask.engine.id().to_string(),
        model: ask.model,
        effort: ask.effort,
        title,
        prompt: ask.task,
        cwd: cwd.to_string_lossy().into_owned(),
        access: access.as_str().to_string(),
        network,
        agreed_words,
        queued: true,
    };
    let _gate = state.runs.gate.lock().await;
    let id = q::insert(&state.pool, &run, now_ms()).await?;
    admit_queued(state).await?;
    let waits = q::get(&state.pool, id).await?.and_then(|r| r.wait_text);
    Ok(Started { id, access, network, waits })
}

/// The conversation must still allow what a finished run was given.
pub(super) async fn still_allowed(state: &AppState, run: &RunRow) -> ServiceResult<()> {
    let asking = conversation(state, run.thread_id).await?;
    let engine = EngineKind::parse(&run.engine).ok_or_else(|| ServiceError::Internal(format!("unknown engine {}", run.engine)))?;
    let highest = highest(state, &asking, engine).await?;
    if Access::parse(&run.access).is_none_or(|a| a > highest) {
        return Err(ServiceError::Conflict(format!("sub-agent {} has access {}, above what this conversation can give now: {}", run.id, run.access, highest.as_str())));
    }
    ready(state, engine).await
}

/// Starts the waiting runs that fit, oldest first; the gate is held.
pub(super) async fn admit_queued(state: &AppState) -> ServiceResult<()> {
    for run in q::live(&state.pool).await?.iter().filter(|r| r.state == "queued") {
        if let Some(why) = room::reason(state, run).await? {
            q::set_wait(&state.pool, run.id, &why).await?;
        } else if q::to_state(&state.pool, run.id, &["queued"], "running", None, now_ms()).await? {
            state.runs.starting().insert(run.id);
            let follow_up = state.runs.next().remove(&run.id);
            tokio::spawn(launch(state.clone(), run.id, follow_up));
        }
    }
    Ok(())
}

fn perm_mode<'a>(state: &AppState, topic: &'a topics_q::TopicRow, engine: &str, access: Access) -> &'a str {
    let mode = worker_mode(state, topic, engine).0;
    // In plan mode Claude Code swaps the model asked for; a reading child has nothing to plan.
    if mode == "plan" && access == Access::Read && engine == EngineKind::ClaudeCode.id() { "default" } else { mode }
}

/// The only builder of a sub-agent's worker: engine, model and effort come from the row.
async fn spec_of(state: &AppState, run: &RunRow, follow_up: Option<&str>) -> ServiceResult<WorkerSpec> {
    let asking = conversation(state, run.thread_id).await?;
    let areas = Areas::of(&state.config, asking.topic.id, &asking.topic.folder);
    ensure_layout(&areas).map_err(|e| ServiceError::Internal(format!("the topic folders were not made: {e}")))?;
    let access = Access::parse(&run.access).ok_or_else(|| ServiceError::Internal(format!("unknown access {}", run.access)))?;
    let cwd = PathBuf::from(&run.cwd);
    let writable = match access {
        Access::Work if cwd == areas.folder => vec![cwd.clone(), areas.scratch.clone()],
        Access::Work => vec![cwd.clone()],
        Access::Read | Access::Full => Vec::new(),
    };
    // Its status line's cost is all this token gives: Nier's hook refuses what a sub-agent would ask.
    let mut env = Vec::new();
    if state.engine.has(&run.engine, "permission_hold") {
        let token = crate::services::auth::random_token();
        q::set_token(&state.pool, run.id, &crate::services::workers::token_hash(&token)).await?;
        env.push(("NIER_WORKER_TOKEN".to_string(), token));
    }
    let repos = folder_trust::repos_for_worker(state, &run.engine).await;
    let resume = run.session_id.clone().map(|session| Resume { session, fork: false });
    let managed = run.engine == EngineKind::Codex.id() && access == Access::Full && parent_of(state, &asking) != Parent::Unchecked;
    Ok(WorkerSpec {
        name: run_name(&run.engine, run.id),
        cwd,
        model: run.model.clone(),
        effort: run.effort.clone(),
        perm_mode: perm_mode(state, &asking.topic, &run.engine, access).to_string(),
        env,
        settings_dir: state.config.workers_dir.join(format!("sub-{}", run.id)),
        bootstrap: follow_up.map(from_app).or_else(|| resume.is_none().then(|| from_app(&run.prompt))),
        rules: worker_rules(&state.config)?,
        extra_dirs: std::iter::once(areas.scratch).chain(repos).collect(),
        allow_rules: perm_rules::allow_list(state, asking.topic.id).await?,
        resume,
        ephemeral: false,
        confine: None,
        limits: Some(Limits { access, network: run.network, writable, deny_read: state.config.secret_files().into(), managed }),
    })
}

async fn launch(state: AppState, id: i64, follow_up: Option<String>) {
    if let Err((kind, why)) = launched(&state, id, follow_up).await {
        follow::fail(&state, id, kind, &why).await;
    }
    state.runs.starting().remove(&id);
}

fn start_failed(e: impl std::fmt::Display) -> (FailKind, String) {
    (FailKind::StartFailed, e.to_string())
}

async fn launched(state: &AppState, id: i64, follow_up: Option<String>) -> Result<(), (FailKind, String)> {
    let run = q::get(&state.pool, id).await.map_err(start_failed)?.ok_or_else(|| start_failed("its row is gone"))?;
    folder_trust::check_worker_start(state, &run.engine).await.map_err(start_failed)?;
    // Such an engine takes its first message as it starts: one typed while it starts is lost.
    let (first, later) = if state.engine.has(&run.engine, "first_message") { (follow_up, None) } else { (None, follow_up) };
    let spec = spec_of(state, &run, first.as_deref()).await.map_err(start_failed)?;
    let handle = state.engine.start(spec).await.map_err(|e| {
        let busy = if matches!(e, EngineError::StartBlocked) { "; the computer may be busy, try again" } else { "" };
        (fail_kind_of_start(&e), format!("{e}{busy}"))
    })?;
    if q::get(&state.pool, id).await.map_err(start_failed)?.is_none_or(|r| r.state != "running") {
        follow::finish_process(state, id, &handle_of(&run)).await;
        return Ok(());
    }
    let events = state.engine.events(&handle).await.map_err(start_failed)?;
    let applied = state.engine.applied(&handle).await.unwrap_or_default();
    q::set_applied(&state.pool, id, applied.managed_profile.as_deref(), applied.network).await.map_err(start_failed)?;
    follow::remember_session(state, id, &handle).await;
    follow::spawn(state.clone(), id, handle.clone(), events);
    if let Some(text) = later {
        state.engine.send(&handle, &from_app(&text)).await.map_err(start_failed)?;
    }
    Ok(())
}
