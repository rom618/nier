use crate::AppState;
use crate::db::{events, items, pending};
use crate::error::{ServiceError, ServiceResult};
use crate::services::auth::Person;
use crate::services::items::ItemAnswer;
use crate::services::listeners::propose;
use crate::services::pending::{ALLOW_ALWAYS, AnswerIn};
use crate::services::{form_view, held, scratch_sweep, topic_files};
use serde_json::Value;

/// Every route a limited phone may call, for what stops when the phone is removed; a route that is not here is refused.
pub const ALLOWED: &[(&str, &str)] = &[
    ("GET", "/api/me"),
    ("GET", "/api/stream"),
    ("GET", "/api/topics"),
    ("GET", "/api/chat"),
    ("GET", "/api/chat/sent"),
    ("GET", "/api/workers"),
    ("GET", "/api/items"),
    ("GET", "/api/items/closed"),
    ("GET", "/api/items/{id}/preview"),
    ("GET", "/api/pending"),
    ("GET", "/api/slots"),
    ("GET", "/api/engines"),
    ("GET", "/api/update"),
    ("GET", "/api/rules"),
    ("GET", "/api/update-prompts"),
    ("GET", "/api/update-prompts/{id}/rows"),
    ("POST", "/api/update-prompts/{id}/answer"),
    ("GET", "/api/update-prompts/{id}/changes"),
    ("POST", "/api/update-prompts/{id}/undo"),
    ("GET", "/api/roadmap"),
    ("GET", "/api/search"),
    ("GET", "/api/search/all"),
    ("GET", "/api/usage"),
    ("GET", "/api/stats"),
    ("GET", "/api/accounts/threads"),
    ("GET", "/api/agent-writes"),
    ("GET", "/api/sort/runs"),
    ("GET", "/api/sort/proposals"),
    ("GET", "/api/sort/applied"),
    ("GET", "/api/reader/repos"),
    ("GET", "/api/reader/{repo}/index"),
    ("GET", "/api/reader/{repo}/page"),
    ("GET", "/api/reader/{repo}/search"),
    ("GET", "/api/reader/{repo}/log"),
    ("GET", "/api/threads/{id}/events"),
    ("GET", "/api/threads/{id}/held"),
    ("GET", "/api/threads/{id}/commands"),
    ("GET", "/api/threads/{id}/subagents"),
    ("GET", "/api/threads/{id}/warmups"),
    ("GET", "/api/threads/{id}/activity"),
    ("GET", "/api/threads/{id}/tasks"),
    ("GET", "/api/threads/{id}/history"),
    ("GET", "/api/subagents/{id}/transcript"),
    ("GET", "/api/transcripts/{id}/events"),
    ("GET", "/api/topics/{id}/outbox"),
    ("GET", "/api/topics/{id}/listeners"),
    ("GET", "/api/listeners/{id}/signals"),
    ("GET", "/api/topics/{id}/files"),
    ("GET", "/api/topics/{id}/permissions"),
    ("GET", "/api/topics/{id}/folder"),
    ("GET", "/api/topics/{id}/folder/raw"),
    ("POST", "/api/topics/{id}/folder/preview"),
    ("PUT", "/api/topics/{id}/folder/in/{name}"),
    ("POST", "/api/topics"),
    ("POST", "/api/topics/open"),
    ("POST", "/api/topics/{id}/items/send"),
    ("PUT", "/api/slots"),
    ("POST", "/api/items/{id}/answer"),
    ("POST", "/api/items/{id}/undo"),
    ("POST", "/api/items/{id}/dismiss"),
    ("POST", "/api/sort/proposals/{id}/accept"),
    ("POST", "/api/sort/proposals/{id}/refuse"),
    ("POST", "/api/sort/accept-all"),
    ("POST", "/api/sort/applied/{id}/undo"),
    ("POST", "/api/pending/{id}/answer"),
    ("POST", "/api/threads/{id}/messages"),
    ("POST", "/api/threads/{id}/messages/{event_id}/retry"),
    ("DELETE", "/api/threads/{id}/messages/{event_id}"),
    ("POST", "/api/threads/{id}/held/send"),
    ("DELETE", "/api/threads/{id}/held/{held_id}"),
    ("POST", "/api/threads/{id}/btw"),
    ("POST", "/api/threads/{id}/read"),
    ("POST", "/api/threads/{id}/interrupt"),
    ("POST", "/api/threads/{id}/pause"),
    ("POST", "/api/threads/{id}/done"),
    ("POST", "/api/threads/{id}/resume"),
];

pub fn allows(method: &str, route: Option<&str>) -> bool {
    let method = if method == "HEAD" { "GET" } else { method };
    route.is_some_and(|route| ALLOWED.iter().any(|(m, r)| *m == method && *r == route))
}

fn refuse_if(person: &Person, stays: bool) -> ServiceResult<()> {
    if person.limited && stays { Err(ServiceError::ComputerOnly) } else { Ok(()) }
}

/// What an engine may skip before reading the first character: spaces and characters that show nothing.
fn unseen(c: char) -> bool {
    c.is_whitespace()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
        || matches!(c, '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' | '\u{e0000}'..='\u{e0fff}')
}

/// A phone's words are typed into an agent's terminal: no control key, no shell line, no slash command in any language.
pub fn words<'a>(person: &Person, texts: impl IntoIterator<Item = &'a str>) -> ServiceResult<()> {
    let typed_as_command = |text: &str| {
        let control = text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
        let seen = text.trim_start_matches(unseen);
        let slash = seen.strip_prefix('/').and_then(|rest| rest.split(char::is_whitespace).next()).is_some_and(|word| !word.contains('/'));
        control || slash || seen.starts_with('!')
    };
    refuse_if(person, texts.into_iter().any(typed_as_command))
}

/// An engine chosen at creation could be one that runs commands without asking.
pub fn new_topic(person: &Person, engine: Option<&str>) -> ServiceResult<()> {
    refuse_if(person, engine.is_some())
}

pub fn upload(person: &Person, name: &str, replace: bool) -> ServiceResult<()> {
    refuse_if(person, replace || name.chars().any(char::is_control))
}

/// The file list hides dot files: a phone does not read one by its address either, nor by a link that leads to one.
pub async fn file(state: &AppState, person: &Person, topic_id: i64, path: &str) -> ServiceResult<()> {
    let hidden = |part: &str| part.starts_with('.');
    refuse_if(person, path.split(['/', '\\']).any(hidden))?;
    if !person.limited {
        return Ok(());
    }
    let led = topic_files::below(&topic_files::areas_of(state, topic_id).await?, path)?;
    refuse_if(person, led.components().any(|part| hidden(&part.as_os_str().to_string_lossy())))
}

/// Allow once and Deny only: no saved rule, and a plan is approved without changing the permission mode.
fn permission(person: &Person, payload_json: &str, choice: Option<&str>, allow: Option<bool>) -> ServiceResult<()> {
    let payload: Value = serde_json::from_str(payload_json).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let keeps_mode = matches!(choice, Some("manual" | "keep_planning" | "deny")) || (choice.is_none() && allow == Some(false));
    refuse_if(person, choice == Some(ALLOW_ALWAYS) || (form_view::is_plan(&payload) && !keeps_mode))
}

pub async fn pending_answer(state: &AppState, person: &Person, id: i64, a: &AnswerIn) -> ServiceResult<()> {
    if !person.limited {
        return Ok(());
    }
    let AnswerIn { allow: _, choice, text, answers } = a;
    let answered = answers.iter().flatten().flat_map(|(question, answer)| [question, answer]);
    words(person, choice.iter().chain(text).chain(answered).map(String::as_str))?;
    match pending::get(&state.pool, id).await? {
        Some(row) => permission(person, &row.payload_json, a.choice.as_deref(), a.allow),
        None => Ok(()),
    }
}

pub async fn item_answer(state: &AppState, person: &Person, id: i64, a: &ItemAnswer) -> ServiceResult<()> {
    if !person.limited {
        return Ok(());
    }
    let ItemAnswer { choice, note, also, answers, topic_id: _, text } = a;
    let answered = answers.iter().flatten().flat_map(|(question, answer)| [question, answer]);
    words(person, choice.iter().chain(note).chain(also).chain(text).chain(answered).map(String::as_str))?;
    let Some(item) = items::get(&state.pool, id).await? else { return Ok(()) };
    let choice = a.choice.as_deref();
    refuse_if(person, choice == Some("remove") && scratch_sweep::is_worktree_question(&item))?;
    refuse_if(person, choice == Some("accept") && propose::is(&item))?;
    let Some(pending_id) = item.pending_id else { return Ok(()) };
    match pending::get(&state.pool, pending_id).await? {
        Some(row) => permission(person, &row.payload_json, choice, None),
        None => Ok(()),
    }
}

/// A message written at the computer may hold a shell line: a phone does not send it again.
pub async fn retry(state: &AppState, person: &Person, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let Some(row) = events::live_user_text(&state.pool, thread_id, event_id).await? else { return Ok(()) };
    let body: Value = serde_json::from_str(&row.body_json).map_err(|e| ServiceError::Internal(e.to_string()))?;
    words(person, body.get("text").and_then(Value::as_str))
}

pub async fn held_send(state: &AppState, person: &Person, thread_id: i64) -> ServiceResult<()> {
    let rows = held::list(state, thread_id).await?;
    words(person, rows.iter().map(|r| r.text.as_str()))
}
