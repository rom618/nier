//! What an agent of nier-update may call. Worked out at each call from its worker's thread and the open run, so the limit holds for any key of that worker and ends with the run.

use super::file::Kind;
use crate::AppState;
use crate::db::items as iq;
use crate::db::topics as tq;
use crate::db::update_runs::{self as runs_q, RunRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_keys::{self, AgentKey};
use crate::services::change_log::actor_of;
use crate::services::peer::{Peer, ProcPeer, Verdict};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// Every worker outside nier-update, and the person's own keys.
    Free,
    ReadOnly,
    Run(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Must be a row of the run.
    Changed,
    /// Must only not be private.
    Named,
}

/// A target of a call: from the path, or a field of the body.
#[derive(Clone, Copy, Debug)]
pub enum At {
    Item(Use),
    Topic(Use),
    Thread(Use),
    ToTopic(&'static str, Use),
    ToThread(&'static str, Use),
    ToItem(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub enum Rule {
    Read(&'static [At]),
    /// The handler leaves private topics out.
    List,
    Change(Kind, &'static [At]),
    OwnUndo,
    Run,
    Never,
}

use At::{Item, Thread, ToItem, ToThread, ToTopic, Topic};
use Rule::{Change, List, Never, OwnUndo, Read, Run};
use Use::{Changed, Named};

const ITEM: &[At] = &[Item(Changed)];
const TOPIC: &[At] = &[Topic(Changed)];
const THREAD: &[At] = &[Thread(Changed)];

/// Every agent route. One that is missing is refused, and a test fails until it is listed.
pub const RULES: &[(&str, &str, Rule)] = &[
    ("GET", "/api/agent", Read(&[])),
    ("GET", "/api/agent/topics", List),
    ("POST", "/api/agent/topics", Never),
    ("GET", "/api/agent/topics/{reference}", Read(&[Topic(Named)])),
    ("POST", "/api/agent/topics/{reference}/rename", Change(Kind::Topics, TOPIC)),
    ("POST", "/api/agent/topics/{reference}/archive", Change(Kind::Topics, TOPIC)),
    ("POST", "/api/agent/topics/{reference}/merge", Change(Kind::Topics, &[Topic(Changed), ToTopic("into", Changed)])),
    ("POST", "/api/agent/topics/{reference}/move", Change(Kind::Topics, &[Topic(Changed), ToTopic("area", Changed)])),
    ("POST", "/api/agent/topics/{reference}/info", Change(Kind::Goals, TOPIC)),
    ("GET", "/api/agent/topics/{reference}/folder", Read(&[Topic(Named)])),
    ("GET", "/api/agent/topics/{reference}/folder/raw", Read(&[Topic(Named)])),
    ("GET", "/api/agent/search", Read(&[])),
    ("GET", "/api/agent/usage", Read(&[])),
    ("GET", "/api/agent/stats", Never),
    ("GET", "/api/agent/threads/{id}/events", Read(&[Thread(Named)])),
    ("POST", "/api/agent/threads/{id}/events/move", Change(Kind::Threads, &[Thread(Changed), ToThread("to_thread", Changed)])),
    ("POST", "/api/agent/threads/{id}/move", Change(Kind::Threads, &[Thread(Changed), ToTopic("to", Changed)])),
    ("POST", "/api/agent/threads/{id}/rename", Change(Kind::Threads, THREAD)),
    ("POST", "/api/agent/threads/{id}/archive", Change(Kind::Threads, THREAD)),
    ("POST", "/api/agent/threads/{id}/unarchive", Change(Kind::Threads, THREAD)),
    ("POST", "/api/agent/threads", Never),
    ("POST", "/api/agent/threads/{id}/engine", Never),
    ("GET", "/api/agent/threads/{id}/worker", Never),
    ("GET", "/api/agent/transcripts", Never),
    ("POST", "/api/agent/transcripts/scan", Never),
    ("POST", "/api/agent/transcripts/groups/attach", Never),
    ("POST", "/api/agent/transcripts/{id}/attach", Never),
    ("POST", "/api/agent/transcripts/{id}/cull", Never),
    ("POST", "/api/agent/scratch/sweep", Never),
    ("POST", "/api/agent/todo/import", Never),
    ("GET", "/api/agent/items", List),
    ("POST", "/api/agent/items", Change(Kind::Tasks, &[ToTopic("topic", Named), ToItem("after_item")])),
    ("POST", "/api/agent/items/{id}/close", Change(Kind::Tasks, ITEM)),
    ("POST", "/api/agent/items/{id}/reopen", Change(Kind::Tasks, ITEM)),
    ("POST", "/api/agent/items/{id}/update", Change(Kind::Tasks, &[Item(Changed), ToTopic("topic", Named), ToItem("after_item")])),
    ("POST", "/api/agent/items/{id}/owner", Change(Kind::Tasks, ITEM)),
    ("GET", "/api/agent/sort/runs", Never),
    ("GET", "/api/agent/sort/proposals", Never),
    ("POST", "/api/agent/sort/propose", Never),
    ("POST", "/api/agent/sort/sessions/propose", Never),
    ("POST", "/api/agent/sort/accept-all", Never),
    ("POST", "/api/agent/sort/proposals/{id}/accept", Never),
    ("POST", "/api/agent/sort/proposals/{id}/refuse", Never),
    ("GET", "/api/agent/sort/applied", Never),
    ("POST", "/api/agent/undo/{id}", OwnUndo),
    ("GET", "/api/agent/writes", Never),
    ("GET", "/api/agent/update/left", Run),
    ("POST", "/api/agent/update/reviewed", Run),
];

/// The Nier tools an agent of nier-update keeps: none of them reaches another topic or closes a task.
pub const VERBS: &[&str] = &["question", "approve", "blocked", "done", "paused", "status", "delivered", "decided", "costly", "problem", "check-this", "task-add", "task-update"];

pub struct Call<'a> {
    pub method: &'a str,
    pub route: &'a str,
    pub params: &'a HashMap<String, String>,
    pub query: &'a HashMap<String, String>,
    pub body: &'a Value,
}

pub async fn gate(state: &AppState, key: &AgentKey) -> ServiceResult<Gate> {
    match agent_keys::worker_thread(&state.pool, key).await? {
        Some(thread_id) => gate_of_thread(state, thread_id).await,
        None => Ok(Gate::Free),
    }
}

pub async fn gate_of_thread(state: &AppState, thread_id: i64) -> ServiceResult<Gate> {
    let Some(thread) = tq::get_thread(&state.pool, thread_id).await? else { return Ok(Gate::Free) };
    if !crate::services::topic_roles::is_update(state, thread.topic_id).await? {
        return Ok(Gate::Free);
    }
    Ok(match runs_q::open(&state.pool).await? {
        Some(run) if run.thread_id == thread_id => Gate::Run(run.id),
        _ => Gate::ReadOnly,
    })
}

/// The limit of a call: that of the update conversation when its worker's session makes it, whatever key it uses, else the key's.
pub async fn gate_of_call(state: &AppState, key: &AgentKey, peer: Option<&Peer>) -> ServiceResult<Gate> {
    if !state.sessions.reads_sessions() {
        other_key(state, key, peer).await?;
    } else if let Some(thread_id) = calling_thread(state, peer).await? {
        let gate = gate_of_thread(state, thread_id).await?;
        if gate != Gate::Free {
            return Ok(gate);
        }
    }
    gate(state, key).await
}

/// Where the caller's session cannot be read, an agent takes its worker's key during a run: a key made by hand would have no limit.
async fn other_key(state: &AppState, key: &AgentKey, peer: Option<&Peer>) -> ServiceResult<()> {
    if key.name.starts_with(agent_keys::WORKER_PREFIX) || runs_q::open(&state.pool).await?.is_none() {
        return Ok(());
    }
    let Some(peer) = peer else { return Ok(()) };
    match peer.verdict(Arc::new(ProcPeer)).await {
        Verdict::Agent { .. } => Err(ServiceError::Forbidden("an update is running: use NIER_AGENT_KEY".into())),
        _ => Ok(()),
    }
}

/// The conversation whose agent session the calling process runs in; asked only while nier-update has a live worker.
async fn calling_thread(state: &AppState, peer: Option<&Peer>) -> ServiceResult<Option<i64>> {
    let Some(peer) = peer else { return Ok(None) };
    let Some(topic) = crate::db::topic_roles::topic_of(&state.pool, crate::services::topic_roles::UPDATE).await? else { return Ok(None) };
    if !crate::db::workers::any_live_in_topic(&state.pool, topic).await? {
        return Ok(None);
    }
    let Verdict::Agent { pid, .. } = peer.verdict(Arc::new(ProcPeer)).await else { return Ok(None) };
    let Some(token) = state.sessions.worker_token(pid) else { return Ok(None) };
    Ok(crate::db::workers::by_token_hash(&state.pool, &crate::services::workers::token_hash(&token)).await?.map(|w| w.thread_id))
}

pub async fn check(state: &AppState, gate: &Gate, call: &Call<'_>) -> ServiceResult<()> {
    let method = if call.method == "HEAD" { "GET" } else { call.method };
    let rule = RULES.iter().find(|(m, r, _)| *m == method && *r == call.route).map_or(Never, |(_, _, rule)| *rule);
    let run = match gate {
        Gate::Free => return Ok(()),
        Gate::Run(id) => runs_q::get(&state.pool, *id).await?,
        Gate::ReadOnly => None,
    };
    match rule {
        Never => Err(refused(state, run.as_ref(), "This is not among them.").await?),
        List => match call.query.get("topic") {
            Some(topic) => topic_row(state, topic).await.map(|_| ()),
            None => Ok(()),
        },
        Read(targets) => at_each(state, run.as_ref(), targets, call).await,
        Change(kind, targets) => {
            let Some(run) = run.as_ref() else { return Err(refused(state, None, "").await?) };
            if !may_change(state, run).contains(&kind) {
                let kind = words(&[kind]);
                return Err(refused(state, Some(run), &format!("{}{} are not among them.", kind[..1].to_uppercase(), &kind[1..])).await?);
            }
            at_each(state, Some(run), targets, call).await?;
            match kind {
                Kind::Goals => goal_only(state, run, call).await,
                Kind::Tasks if call.route == "/api/agent/items" && call.body["owner"] == "person" => Err(refused(state, Some(run), "A new task for the user is not one of them.").await?),
                _ => Ok(()),
            }
        }
        OwnUndo => own_undo(state, run.as_ref(), call).await,
        Run if run.is_some() => Ok(()),
        Run => Err(refused(state, None, "").await?),
    }
}

fn may_change(state: &AppState, run: &RunRow) -> Vec<Kind> {
    state.update_prompts.iter().find(|f| f.front.id == run.prompt_id).map(|f| f.front.may_change.clone()).unwrap_or_default()
}

pub(super) fn words(kinds: &[Kind]) -> String {
    let name = |k: &Kind| match k {
        Kind::Tasks => "tasks",
        Kind::Goals => "goals",
        Kind::Topics => "topics",
        Kind::Threads => "threads",
    };
    kinds.iter().map(name).collect::<Vec<_>>().join(", ")
}

async fn refused(state: &AppState, run: Option<&RunRow>, why: &str) -> ServiceResult<ServiceError> {
    let allowed = match run {
        Some(run) => format!("This update may change: {}, and only the {} it listed. {why}", words(&may_change(state, run)), runs_q::row_count(&state.pool, run.id).await?),
        None => "No update is running: this conversation changes nothing.".to_string(),
    };
    Ok(ServiceError::Forbidden(format!("{allowed} Do not look for another way: say it in one line to the user.")))
}

async fn at_each(state: &AppState, run: Option<&RunRow>, targets: &[At], call: &Call<'_>) -> ServiceResult<()> {
    for at in targets {
        at_one(state, run, *at, call).await?;
    }
    Ok(())
}

fn number(text: &str, what: &str) -> ServiceResult<i64> {
    text.trim().parse().map_err(|_| ServiceError::BadRequest(format!("give the {what}'s id")))
}

fn param<'a>(call: &'a Call<'_>, name: &str) -> ServiceResult<&'a str> {
    call.params.get(name).map(String::as_str).ok_or_else(|| ServiceError::Internal(format!("route without {name}")))
}

/// A field of the body that names a target; the handler refuses a missing or ill-typed one itself.
fn field(call: &Call<'_>, name: &str) -> Option<String> {
    match call.body.get(name)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A private topic answers as one that does not exist.
async fn visible(state: &AppState, topic_id: Option<i64>) -> ServiceResult<()> {
    let Some(id) = topic_id else { return Ok(()) };
    match tq::get_topic(&state.pool, id).await? {
        Some(topic) if !topic.private => Ok(()),
        _ => Err(ServiceError::NotFound),
    }
}

/// Topics are named by id: a name that fits several would list private ones.
async fn topic_row(state: &AppState, reference: &str) -> ServiceResult<i64> {
    let id = number(reference, "topic")?;
    visible(state, Some(id)).await?;
    Ok(id)
}

async fn at_one(state: &AppState, run: Option<&RunRow>, at: At, call: &Call<'_>) -> ServiceResult<()> {
    let (listed, how) = match at {
        Item(how) => (Some(item_listed(state, run, number(param(call, "id")?, "item")?).await?), how),
        ToItem(name) => match field(call, name) {
            Some(value) => (Some(item_listed(state, run, number(&value, "item")?).await?), Named),
            None => return Ok(()),
        },
        Topic(how) => (Some(topic_listed(state, run, topic_row(state, param(call, "reference")?).await?).await?), how),
        ToTopic(name, how) => match field(call, name) {
            Some(value) => (Some(topic_listed(state, run, topic_row(state, &value).await?).await?), how),
            None => return Ok(()),
        },
        Thread(how) => (Some(thread_listed(state, run, number(param(call, "id")?, "thread")?).await?), how),
        ToThread(name, how) => match field(call, name) {
            Some(value) => (Some(thread_listed(state, run, number(&value, "thread")?).await?), how),
            None => return Ok(()),
        },
    };
    if how == Changed && listed != Some(true) {
        return Err(refused(state, run, "That one is not among them.").await?);
    }
    Ok(())
}

/// Listed by the run, under a listed topic, or added by the run itself.
async fn item_listed(state: &AppState, run: Option<&RunRow>, id: i64) -> ServiceResult<bool> {
    let item = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    visible(state, item.topic_id).await?;
    let Some(run) = run else { return Ok(false) };
    Ok(runs_q::touches(&state.pool, run.id, &actor_of(run.id), id, item.topic_id).await?)
}

async fn topic_listed(state: &AppState, run: Option<&RunRow>, id: i64) -> ServiceResult<bool> {
    let Some(run) = run else { return Ok(false) };
    Ok(runs_q::has_row(&state.pool, run.id, "topic", id).await?)
}

async fn thread_listed(state: &AppState, run: Option<&RunRow>, id: i64) -> ServiceResult<bool> {
    let thread = tq::get_thread(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    visible(state, Some(thread.topic_id)).await?;
    topic_listed(state, run, thread.topic_id).await
}

const RUN_GOAL_MAX_CHARS: usize = 200;

/// The goal alone, and only a topic without one, or whose goal this run wrote.
async fn goal_only(state: &AppState, run: &RunRow, call: &Call<'_>) -> ServiceResult<()> {
    if call.body["goal"].as_str().is_some_and(|g| g.trim().chars().count() > RUN_GOAL_MAX_CHARS) {
        return Err(ServiceError::BadRequest(format!("an update writes goals of at most {RUN_GOAL_MAX_CHARS} characters")));
    }
    if ["notes", "doc_page"].iter().any(|f| call.body.get(f).is_some_and(|v| !v.is_null())) {
        return Err(refused(state, Some(run), "Only the goal of a topic may be written.").await?);
    }
    let id = number(param(call, "reference")?, "topic")?;
    let topic = tq::get_topic(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if crate::services::info_change::may_rewrite_goal(state, &topic, &actor_of(run.id)).await? {
        return Ok(());
    }
    Err(refused(state, Some(run), "That topic already has a goal.").await?)
}

async fn own_undo(state: &AppState, run: Option<&RunRow>, call: &Call<'_>) -> ServiceResult<()> {
    let Some(run) = run else { return Err(refused(state, None, "").await?) };
    let row = crate::db::agent::get_applied(&state.pool, number(param(call, "id")?, "change")?).await?.ok_or(ServiceError::NotFound)?;
    if row.actor != actor_of(run.id) {
        return Err(refused(state, Some(run), "That change is not one of this run.").await?);
    }
    visible(state, row.topic_id).await
}

/// A Nier tool, or a message to another topic (`None`).
pub async fn tool(state: &AppState, thread_id: i64, verb: Option<&str>) -> ServiceResult<()> {
    if verb.is_some_and(|v| VERBS.contains(&v)) || gate_of_thread(state, thread_id).await? == Gate::Free {
        return Ok(());
    }
    Err(ServiceError::Forbidden("not in an update conversation: it changes only what its update lists. Say it in one line to the user.".into()))
}
