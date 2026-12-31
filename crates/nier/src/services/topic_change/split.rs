use axum::http::StatusCode;
use crate::util::said::shown;
use crate::util::said::{Said, said};
use crate::AppState;
use crate::db::agent::AppliedRow;
use crate::db::now_ms;
use crate::db::sort::{self as sq, EventSnap, SplitPartRows, SplitUndo, ThreadSnap};
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::change_log::{busy, carry_handoff, record_external};
use crate::services::{slots, topic_files, topics};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;
use crate::services::ports::not_stopped;

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct SplitRange {
    pub thread_id: i64,
    pub from_event: i64,
    #[serde(default)]
    pub to_event: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct SplitPart {
    pub name: String,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub threads: Vec<i64>,
    #[serde(default)]
    pub range: Option<SplitRange>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SplitTopic {
    pub topic_id: i64,
    pub name: String,
    pub thread_id: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SplitOut {
    pub id: Option<i64>,
    pub dry_run: bool,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<Said>,
    pub plan: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_said: Vec<Said>,
    pub topics: Vec<SplitTopic>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SplitBefore {
    source_state: String,
    threads: Vec<ThreadSnap>,
    moved: Vec<i64>,
    events: Vec<EventSnap>,
    read_seqs: Vec<(i64, i64)>,
    created_topics: Vec<i64>,
    created_threads: Vec<i64>,
    range_threads: Vec<i64>,
}

struct Planned {
    name: String,
    goal: Option<String>,
    threads: Vec<i64>,
    range: Vec<EventSnap>,
}

fn moved_said(n: usize, threads: bool) -> Said {
    match (threads, n) {
        (true, 1) => said!("{n} thread moved", n = n),
        (true, _) => said!("{n} threads moved", n = n),
        (false, 1) => said!("{n} message moved", n = n),
        (false, _) => said!("{n} messages moved", n = n),
    }
}

pub(crate) fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

pub(crate) fn items_said(n: usize) -> Said {
    if n == 1 { said!("{n} item", n = n) } else { said!("{n} items", n = n) }
}

fn threads_said(n: usize) -> Said {
    if n == 1 { said!("{n} thread", n = n) } else { said!("{n} threads", n = n) }
}

pub(crate) fn messages_said(n: usize) -> Said {
    if n == 1 { said!("{n} message", n = n) } else { said!("{n} messages", n = n) }
}

async fn ensure_free(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    if busy(state, thread_id) {
        return Err(ServiceError::Conflict(shown!("a thread of the split is working; split when it is idle").into()));
    }
    if crate::db::pending::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Err(ServiceError::Conflict(shown!("a thread of the split waits for an answer; answer it first").into()));
    }
    Ok(())
}

pub async fn apply(state: &AppState, source_id: i64, parts: Vec<SplitPart>, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<SplitOut> {
    let source = super::fixed::free_topic(state, source_id).await?;
    if source.state == "archived" {
        return Err(ServiceError::Told(StatusCode::CONFLICT, said!("{name} is archived", name = source.name)));
    }
    if parts.is_empty() {
        return Err(ServiceError::BadRequest(shown!("a split needs at least one part").into()));
    }
    let threads = tq::threads_of_topic(&state.pool, source.id).await?;
    let mut names = HashSet::new();
    let mut moved = HashSet::new();
    let mut ranged = HashSet::new();
    let mut planned = Vec::new();
    for p in parts {
        let name = topics::valid_name(&p.name)?;
        if !names.insert(name.to_lowercase()) {
            return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("two parts are named {name}", name = name)));
        }
        if tq::get_topic_by_name(&state.pool, &name).await?.is_some() {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("a topic named {name} exists", name = name)));
        }
        for t in &p.threads {
            if !threads.iter().any(|x| x.id == *t) {
                return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("thread {t} is not in {topic}", t = t, topic = source.name)));
            }
            if !moved.insert(*t) {
                return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("thread {t} is in two parts", t = t)));
            }
            ensure_free(state, *t).await?;
        }
        let range = match &p.range {
            Some(r) => {
                if !threads.iter().any(|x| x.id == r.thread_id) {
                    return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("thread {thread} is not in {topic}", thread = r.thread_id, topic = source.name)));
                }
                if !ranged.insert(r.thread_id) {
                    return Err(ServiceError::BadRequest(shown!("one thread gives messages to one part only").into()));
                }
                let events = sq::range_events(&state.pool, r.thread_id, r.from_event, r.to_event).await?;
                if events.first().map(|e| e.id) != Some(r.from_event) || r.to_event.is_some_and(|to| events.last().map(|e| e.id) != Some(to)) {
                    return Err(ServiceError::BadRequest(shown!("the message range is not a span of that thread").into()));
                }
                ensure_free(state, r.thread_id).await?;
                events
            }
            None => Vec::new(),
        };
        planned.push(Planned { name, goal: p.goal.map(|g| g.trim().to_string()).filter(|g| !g.is_empty()), threads: p.threads, range });
    }
    if let Some(t) = ranged.iter().find(|t| moved.contains(*t)) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("thread {t} cannot both move and give messages", t = t)));
    }
    let emptied = threads.iter().all(|t| moved.contains(&t.id));
    if emptied && source.kind == "chat" {
        return Err(ServiceError::BadRequest(shown!("Chat keeps its conversation; split a message range out of it instead").into()));
    }
    let title = |id: i64| threads.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
    let mut plan = Vec::new();
    for p in &planned {
        plan.push(match &p.goal {
            Some(g) => said!("create the task topic {name} (goal: {goal})", name = p.name, goal = g),
            None => said!("create the task topic {name}", name = p.name),
        });
        for t in &p.threads {
            let items = sq::item_ids_of_thread(&state.pool, *t).await?.len();
            plan.push(said!("move the thread {title} with {items} into {part}", title = title(*t), items = items_said(items), part = p.name));
        }
        if let Some(first) = p.range.first() {
            plan.push(said!("move {messages} of {title} into a new thread of {part}", messages = messages_said(p.range.len()), title = title(first.thread_id), part = p.name));
        }
    }
    if emptied {
        plan.push(said!("archive {source}: no thread stays there, its slot goes to {name}", source = source.name, name = planned[0].name));
    }
    let restarted: Vec<String> = moved.iter().chain(ranged.iter()).map(|t| title(*t)).collect();
    if !restarted.is_empty() {
        plan.push(said!("the workers of {titles} restart with a handoff", titles = restarted.join(", ")));
    }
    let (plan, plan_said): (Vec<String>, Vec<Said>) = (plan.iter().map(Said::to_string).collect(), plan);
    let list = planned.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
    let threads_moved = moved.len();
    let messages: usize = planned.iter().map(|p| p.range.len()).sum();
    let tail = match (threads_moved, messages) {
        (0, 0) => Said::words(String::new()),
        (t, 0) => said!("; {threads}", threads = moved_said(t, true)),
        (0, m) => said!("; {messages}", messages = moved_said(m, false)),
        (t, m) => said!("; {threads}, {messages}", threads = moved_said(t, true), messages = moved_said(m, false)),
    };
    if dry_run {
        let summary = if planned.len() == 1 { said!("creates the topic {list}{tail}", list = list, tail = tail) } else { said!("creates {n} topics: {list}{tail}", n = planned.len(), list = list, tail = tail) };
        return Ok(SplitOut { id: None, dry_run, summary: summary.text.clone(), said: Some(summary), plan, plan_said, topics: Vec::new() });
    }
    let snaps = sq::thread_snaps(&state.pool, source.id).await?;
    let mut read_seqs = Vec::new();
    for t in &ranged {
        read_seqs.push((*t, sq::read_seq(&state.pool, *t).await?));
    }
    for t in moved.iter().chain(ranged.iter()) {
        state.stop_thread(*t).await.map_err(|e| not_stopped(shown!("a worker of the split"), e))?;
    }
    let rows: Vec<SplitPartRows> = planned.iter().map(|p| SplitPartRows { name: p.name.clone(), goal: p.goal.clone(), threads: p.threads.clone(), range: p.range.iter().map(|e| e.id).collect() }).collect();
    let sources: Vec<i64> = ranged.iter().copied().collect();
    let (made, archived) = sq::split_apply(&state.pool, source.id, &sources, &rows, &state.config.topics_dir, state.config.permission_judge.new_topic_mode(), now_ms()).await?;
    for (m, p) in made.iter().zip(&planned) {
        topic_files::ensure_layout(&topic_files::Areas::of(&state.config, m.topic_id, &m.folder)).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
        for t in &p.threads {
            carry_handoff(Path::new(&source.folder), Path::new(&m.folder), *t);
        }
    }
    if archived {
        slots::hand_over(state, source.id, made[0].topic_id).await?;
    }
    let before = SplitBefore {
        source_state: source.state.clone(),
        threads: snaps,
        moved: moved.iter().copied().collect(),
        events: planned.iter().flat_map(|p| p.range.iter().cloned()).collect(),
        read_seqs,
        created_topics: made.iter().map(|m| m.topic_id).collect(),
        created_threads: made.iter().flat_map(|m| m.created_threads.iter().copied()).collect(),
        range_threads: made.iter().filter_map(|m| m.range_thread).collect(),
    };
    let summary = if planned.len() == 1 { said!("created the topic {list}{tail}", list = list, tail = tail) } else { said!("created the topics {list}{tail}", list = list, tail = tail) };
    let mut touched = vec![source.id];
    touched.extend(made.iter().map(|m| m.topic_id));
    let id = record_external(state, Some(source.id), "split", Some(list.as_str()), &before, &summary, touched, actor, proposal_id).await?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    let topics = made.iter().zip(&planned).map(|(m, p)| SplitTopic { topic_id: m.topic_id, name: p.name.clone(), thread_id: m.open_thread }).collect();
    Ok(SplitOut { id: Some(id), dry_run, summary: summary.text.clone(), said: Some(summary), plan, plan_said, topics })
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<Said>) -> ServiceResult<()> {
    let before: SplitBefore = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    let source_id = row.topic_id.ok_or_else(|| ServiceError::Internal("split record has no topic".into()))?;
    let source = tq::get_topic(&state.pool, source_id).await?.ok_or(ServiceError::NotFound)?;
    let known: HashSet<i64> = before.events.iter().map(|e| e.id).collect();
    for t in &before.range_threads {
        if sq::event_snaps(&state.pool, &[*t]).await?.iter().any(|e| !known.contains(&e.id)) {
            return Err(ServiceError::Conflict(shown!("a split-off thread has new messages since the split; undo refused").into()));
        }
    }
    for (t, _) in &before.read_seqs {
        let back: Vec<EventSnap> = before.events.iter().filter(|e| e.thread_id == *t).cloned().collect();
        if sq::seqs_taken(&state.pool, *t, &back).await? {
            return Err(ServiceError::Conflict(shown!("the thread the messages came from has new messages since the split; undo refused").into()));
        }
    }
    let mut names = Vec::new();
    let mut folders = Vec::new();
    for id in &before.created_topics {
        let t = tq::get_topic(&state.pool, *id).await?.ok_or(ServiceError::NotFound)?;
        folders.push(t.folder.clone());
        let allowed: HashSet<i64> = before.moved.iter().chain(&before.created_threads).copied().collect();
        if tq::threads_of_topic(&state.pool, t.id).await?.iter().any(|x| !allowed.contains(&x.id)) {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("{name} got another thread since the split; undo refused", name = t.name)));
        }
        names.push(t.name);
    }
    let all: Vec<i64> = before.moved.iter().chain(&before.created_threads).chain(before.read_seqs.iter().map(|(t, _)| t)).copied().collect();
    if all.iter().any(|t| busy(state, *t)) {
        return Err(ServiceError::Conflict(shown!("a thread of the split is working; try again when it is idle").into()));
    }
    if !before.moved.is_empty() {
        changes.push(said!("move {threads} back to {source}", threads = threads_said(before.moved.len()), source = source.name));
    }
    if !before.events.is_empty() {
        changes.push(said!("put {messages} back where they were", messages = messages_said(before.events.len())));
    }
    changes.push(said!("archive {names}", names = names.join(", ")));
    if source.state != before.source_state {
        changes.push(said!("set {source} back to {state}", source = source.name, state = before.source_state));
    }
    if dry_run {
        return Ok(());
    }
    for t in &all {
        state.retire_thread(*t).await;
    }
    let u = SplitUndo {
        source: source.id,
        source_state: &before.source_state,
        moved: &before.moved,
        threads: &before.threads,
        events: &before.events,
        read_seqs: &before.read_seqs,
        created_threads: &before.created_threads,
        created_topics: &before.created_topics,
    };
    sq::split_undo(&state.pool, &u, now_ms()).await?;
    for folder in &folders {
        for t in &before.moved {
            carry_handoff(Path::new(folder), Path::new(&source.folder), *t);
        }
    }
    if source.state != before.source_state && let Some(first) = before.created_topics.first() {
        slots::hand_over(state, *first, source.id).await?;
    }
    for id in &before.created_topics {
        slots::release(state, *id).await?;
    }
    Ok(())
}
