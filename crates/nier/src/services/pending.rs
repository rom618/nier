use crate::util::said::{Said, said, shown};
use crate::AppState;
use crate::db::pending::{self as q, PendingRow};
use crate::db::items::{self as items_q, By, NewItem};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::message::{check_length, with_also};
use crate::services::form_view::permission_summary;
use crate::services::{pending_answer, pending_preface};
pub use crate::services::pending_answer::{HOOK_RECONNECT, WHY_NOT_ASKED_AGAIN, held_by_hook};
pub use crate::services::pending_decision::*;
use crate::services::stream::StreamMsg;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::oneshot;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AnswerOut {
    pub answered: bool,
    pub delivered: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct PendingView {
    pub id: i64,
    pub thread_id: i64,
    pub kind: String,
    pub summary: String,
    pub choices: Vec<Choice>,
    pub allow_other: bool,
    pub payload: Value,
    pub created: i64,
    pub needs_you: bool,
}

pub use crate::services::model::item::Choice;

pub fn normalize_choices(data: Option<&Value>) -> Vec<Choice> {
    let Some(list) = data.and_then(|d| d.get("choices")).and_then(Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|c| match c {
            Value::String(s) => Some(Choice { id: s.clone(), label: s.clone(), said: None }),
            Value::Object(o) => {
                let label = o.get("label").and_then(Value::as_str)?.to_string();
                let id = o.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| label.clone());
                Some(Choice { id, label, said: None })
            }
            _ => None,
        })
        .collect()
}

impl From<PendingRow> for PendingView {
    fn from(r: PendingRow) -> Self {
        let payload: Value = serde_json::from_str(&r.payload_json).unwrap_or(Value::Null);
        let summary = if r.kind == "permission" { permission_summary(&payload) } else { payload.get("text").and_then(Value::as_str).unwrap_or("").to_string() };
        let choices = normalize_choices(Some(&payload));
        let allow_other = payload.get("allow_other").and_then(Value::as_bool).unwrap_or(true);
        PendingView { id: r.id, thread_id: r.thread_id, kind: r.kind, summary, choices, allow_other, payload, created: r.created, needs_you: r.hook_lost }
    }
}

/// The hooks of this server's life by pending id; without its sender, a hook no longer waits.
#[derive(Default)]
pub struct Waiters {
    map: Mutex<HashMap<i64, Option<oneshot::Sender<Decision>>>>,
}

impl Waiters {
    fn add(&self, id: i64) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        self.map.lock().unwrap().insert(id, Some(tx));
        rx
    }

    pub fn take(&self, id: i64) -> Option<oneshot::Sender<Decision>> {
        self.map.lock().unwrap().get_mut(&id).and_then(Option::take)
    }

    fn waiting(&self, id: i64) -> Option<bool> {
        self.map.lock().unwrap().get(&id).map(Option::is_some)
    }

    pub fn holds(&self, id: i64) -> bool {
        self.waiting(id) == Some(true)
    }

    /// No hook held `id` since this server started.
    pub fn never_held(&self, id: i64) -> bool {
        self.waiting(id).is_none()
    }
}

pub async fn open(state: &AppState, thread_id: i64, worker_id: Option<i64>, kind: &str, payload: &Value) -> ServiceResult<i64> {
    let id = q::insert(&state.pool, thread_id, worker_id, kind, &payload.to_string(), now_ms()).await?;
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind: kind.to_string(), open: true });
    tracing::info!(target: "applog", component = "pending", thread = thread_id, worker = worker_id, pending = id, kind, "pending asked");
    mirror_pending(state, thread_id, id, kind, payload).await?;
    Ok(id)
}

pub async fn list_open(state: &AppState) -> ServiceResult<Vec<PendingView>> {
    Ok(q::list_open(&state.pool).await?.into_iter().map(PendingView::from).collect())
}

struct HoldGuard {
    state: AppState,
    id: i64,
    armed: bool,
}

pub const WHY_HOOK_GONE: &str = shown!("the agent stopped waiting for it");
pub const WHY_WORKER_DEAD: &str = shown!("the agent's session ended");
pub const WHY_ANSWERED_IN_TERMINAL: &str = shown!("it was answered or closed in the agent's terminal");
pub const WHY_GIVEN_UP: &str = shown!("Claude Code stopped waiting for your answer and went on without it");
const DIALOG_AFTER_HOOK_MS: u64 = 3000;

pub fn expired_notice(summary: &str, why: &str) -> String {
    expired_said(summary, why).text
}

fn expired_said(summary: &str, why: &str) -> Said {
    said!("\"{summary}\" expired before you answered ({why}); ask the agent to run it again if it is still needed.", summary = summary, why = Said::fixed(why))
}

async fn expire_one(state: &AppState, id: i64, why: &str) -> ServiceResult<()> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(()) };
    expire(state, row, why).await
}

pub async fn expire(state: &AppState, row: PendingRow, why: &str) -> ServiceResult<()> {
    if !q::answer(&state.pool, row.id, &json!({"expired": why}).to_string(), "nier", now_ms()).await? {
        return Ok(());
    }
    state.pending_waiters.take(row.id);
    let (id, thread_id, kind) = (row.id, row.thread_id, row.kind.clone());
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind, open: false });
    close_for_pending(state, id, shown!("expired"), crate::db::items::By::Nier).await?;
    let summary = PendingView::from(row).summary;
    let notice = crate::services::conversation::Append { thread_id, kind: "notice", role: "system", body: expired_said(&summary, why).body(), internal: false, source_uuid: None, ts: None };
    crate::services::conversation::append(state, notice).await?;
    Ok(())
}

/// False when an answer got there first.
pub async fn withdraw(state: &AppState, id: i64, reason: &str) -> ServiceResult<bool> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(true) };
    if !q::answer(&state.pool, id, &json!({"withdrawn": reason}).to_string(), "agent", now_ms()).await? {
        return Ok(false);
    }
    state.pending_waiters.take(id);
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: row.thread_id, kind: row.kind, open: false });
    Ok(true)
}

pub async fn expire_for_worker(state: &AppState, worker_id: i64) -> ServiceResult<()> {
    for row in q::list_open(&state.pool).await?.into_iter().filter(|r| r.worker_id == Some(worker_id) && held_by_hook(r)) {
        expire(state, row, WHY_WORKER_DEAD).await?;
    }
    Ok(())
}

pub async fn expire_unheld(state: &AppState) -> ServiceResult<usize> {
    let mut n = 0;
    for row in q::list_open(&state.pool).await? {
        if !held_by_hook(&row) || state.pending_waiters.holds(row.id) || (row.hook_lost && state.dialog_shown(row.thread_id).await) {
            continue;
        }
        expire(state, row, WHY_NOT_ASKED_AGAIN).await?;
        n += 1;
    }
    pending_answer::give_up(state).await?;
    Ok(n)
}

impl HoldGuard {
    fn new(state: &AppState, id: i64) -> (Self, oneshot::Receiver<Decision>) {
        let rx = state.pending_waiters.add(id);
        (Self { state: state.clone(), id, armed: true }, rx)
    }
}

impl Drop for HoldGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (state, id) = (self.state.clone(), self.id);
        state.pending_waiters.take(id);
        tokio::spawn(async move {
            tracing::warn!(target: "applog", component = "pending", pending = id, "permission hook lost");
            bugs::report_with(&state, BugKind::PermissionHookLost, None, &format!("permission hook of pending {id} ended without an answer"), BugContext::default().with("pending_id", id)).await;
            match keeps_form(&state, id).await {
                Ok(true) => return,
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, pending_id = id, "a pending whose hook ended was not checked for an open dialog"),
            }
            if let Err(e) = expire_one(&state, id, WHY_HOOK_GONE).await {
                tracing::warn!(error = %e, pending_id = id, "a pending whose hook ended was not expired");
            }
        });
    }
}

async fn keeps_form(state: &AppState, id: i64) -> ServiceResult<bool> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(false) };
    if row.answered.is_some() || row.kind != "question" || !held_by_hook(&row) { return Ok(false); }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(DIALOG_AFTER_HOOK_MS);
    loop {
        if state.dialog_shown(row.thread_id).await {
            q::set_hook_lost(&state.pool, id, true).await?;
            tracing::info!(target: "applog", component = "pending", pending = id, thread = row.thread_id, "form kept: hook ended, dialog still shown");
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

pub const OVERTAKEN_LINE: &str = shown!("overtaken by your message");

pub const ASK_TOOL: &str = "AskUserQuestion";

pub fn ask_form(payload: &Value) -> Option<Value> {
    if payload.get("tool_name").and_then(Value::as_str) != Some(ASK_TOOL) {
        return None;
    }
    let questions = payload.pointer("/tool_input/questions").and_then(Value::as_array).filter(|q| !q.is_empty())?;
    let text = match questions.len() {
        1 => questions[0].get("question").and_then(Value::as_str).unwrap_or("Question").to_string(),
        n => format!("{n} questions: {}", questions.iter().filter_map(|q| q.get("header").and_then(Value::as_str)).collect::<Vec<_>>().join(", ")),
    };
    let mut form = json!({"verb": "question", "text": text, "questions": questions, "blocking": true, "choices": [], "allow_other": true, "session_id": payload.get("session_id")});
    if let Some(hook) = payload.get("hook_id") {
        form["hook_id"] = hook.clone();
    }
    Some(form)
}

pub async fn hold_permission(state: &AppState, worker_thread: i64, worker_id: i64, payload: Value) -> ServiceResult<Decision> {
    let hook_id = payload.get("hook_id").and_then(Value::as_str).map(str::to_string);
    let (kind, stored) = match ask_form(&payload) {
        Some(form) => ("question", form),
        None => ("permission", payload),
    };
    let again = pending_answer::asked_before(state, worker_id, kind, &stored, hook_id.as_deref()).await?;
    let unread = again.as_ref().is_none_or(|row| pending_preface::unread(&row.payload_json));
    let mut guard = again.map(|row| HoldGuard::new(state, row.id));
    // Looked up once the hook is held: an answer landing meanwhile finds either the hook or its own row.
    if let Some(hook) = &hook_id
        && let Some(decision) = pending_answer::answer_for(state, worker_id, hook).await?
    {
        if let Some((guard, _)) = &mut guard {
            guard.armed = false;
            state.pending_waiters.take(guard.id);
        }
        return Ok(decision);
    }
    let fresh = guard.is_none();
    let (mut guard, rx) = match guard {
        Some(held) => held,
        None => HoldGuard::new(state, q::insert(&state.pool, worker_thread, Some(worker_id), kind, &stored.to_string(), now_ms()).await?),
    };
    let id = guard.id;
    if fresh {
        state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: worker_thread, kind: kind.into(), open: true });
        let tool = stored.get("tool_name").and_then(|t| t.as_str()).map(str::to_string);
        tracing::info!(target: "applog", component = "pending", thread = worker_thread, worker = worker_id, pending = id, kind, tool = tool.as_deref(), "pending asked");
        mirror_pending(state, worker_thread, id, kind, &stored).await?;
    }
    if kind == "question" && unread {
        pending_preface::spawn(state, worker_thread, id);
    }
    let decision = rx.await;
    guard.armed = false;
    decision.map_err(|_| ServiceError::Internal("pending was dropped".into()))
}

pub fn form_answers_text(a: &AnswerIn) -> String {
    match &a.answers {
        Some(m) if !m.is_empty() => m.iter().map(|(q, v)| format!("{q} -> {v}")).chain(said(a).map(|note| format!("Also: {note}"))).collect::<Vec<_>>().join("; "),
        _ => a.text.clone().unwrap_or_else(|| "declined".into()),
    }
}

pub use crate::services::model::item::choice_label;

pub fn question_answer_text(id: i64, payload: &Value, a: &AnswerIn) -> String {
    let choices = normalize_choices(Some(payload));
    let mut parts = Vec::new();
    if let Some(c) = &a.choice {
        parts.push(choice_label(&choices, c));
    }
    if let Some(t) = &a.text {
        parts.push(t.clone());
    }
    format!("Answer to question #{id}: {}", parts.join(" / "))
}

pub fn question_context(id: i64, payload: &Value) -> String {
    format!("Question #{id} was: \"{}\"", payload.get("text").and_then(Value::as_str).unwrap_or(""))
}

fn check_answer(row: &PendingRow, payload: &Value, a: &AnswerIn, permission_allow: Option<bool>) -> ServiceResult<()> {
    if row.kind == "permission" && permission_allow.is_none() {
        return Err(ServiceError::BadRequest(shown!("allow, or choice allow, allow_always or deny, is required for a permission").into()));
    }
    if row.kind == "question" && a.choice.is_none() && a.text.is_none() && a.answers.is_none() {
        return Err(ServiceError::BadRequest(shown!("answers, choice or text is required for a question").into()));
    }
    if payload.get("questions").is_some() && let Some(note) = &a.text {
        check_length(note)?;
    }
    Ok(())
}

pub async fn answer(state: &AppState, id: i64, a: AnswerIn, session: &str) -> ServiceResult<AnswerOut> {
    answer_with_also(state, id, a, None, session).await
}

pub async fn answer_with_also(state: &AppState, id: i64, a: AnswerIn, also: Option<&str>, session: &str) -> ServiceResult<AnswerOut> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.answered.is_some() {
        return Err(ServiceError::Conflict(shown!("already answered").into()));
    }
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
    let permission_allow = allows(&payload, &a);
    check_answer(&row, &payload, &a, permission_allow)?;
    let is_form = row.kind == "question" && payload.get("questions").is_some();
    state.disk.ensure_room()?;
    let mut stored = serde_json::to_value(&a).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let early = pending_answer::awaited(state, &row, &payload);
    if early {
        stored["early"] = json!(true);
    }
    if !q::answer(&state.pool, id, &stored.to_string(), session, now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("already answered").into()));
    }
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: row.thread_id, kind: row.kind.clone(), open: false });
    let waiter = state.pending_waiters.take(id);
    let early = early && (waiter.is_none() || !q::claim_early(&state.pool, id).await?);
    let delivered = match (row.kind.as_str(), waiter) {
        _ if early => false,
        ("permission", Some(tx)) => {
            pending_answer::remember_always(state, &row, &payload, &a).await;
            let sent = tx.send(permission_decision(&payload, &a)).is_ok();
            if sent {
                pending_answer::follow_up(state, &row, &payload, &a).await;
            }
            sent
        }
        ("permission", None) => false,
        ("question", Some(tx)) if is_form => tx.send(form_decision(&payload, &a)).is_ok(),
        ("question", None) if is_form => pending_answer::send_form(state, &row, &payload, &a).await,
        _ => {
            let text = with_also(question_answer_text(id, &payload, &a), also);
            state.send_answer(row.thread_id, Some(&text), &question_context(id, &payload)).await.is_ok()
        }
    };
    let line = answered_line(&row.kind, &payload, &a);
    let decision = match permission_allow {
        Some(true) => "allow",
        Some(false) => "deny",
        None => "answer",
    };
    tracing::info!(target: "applog", component = "pending", thread = row.thread_id, worker = row.worker_id, pending = id, kind = row.kind.as_str(), decision, delivered, early, ms_waited = (now_ms() - row.created).max(0), "pending answered");
    close_for_pending(state, id, &line, crate::db::items::By::Person).await?;
    Ok(AnswerOut { answered: true, delivered })
}

fn answered_line(kind: &str, payload: &Value, a: &AnswerIn) -> String {
    match (kind, allows(payload, a)) {
        ("permission", Some(true)) if a.choice.as_deref() == Some(ALLOW_ALWAYS) => shown!("allowed always").to_string(),
        ("permission", Some(true)) => shown!("allowed").to_string(),
        ("permission", Some(false)) if crate::services::form_view::is_plan(payload) => shown!("kept planning").to_string(),
        ("permission", _) => shown!("denied").to_string(),
        ("question", _) if payload.get("questions").is_some() => form_answers_text(a),
        _ => a.choice.clone().or(a.text.clone()).unwrap_or_default(),
    }
}

pub async fn mirror_pending(state: &AppState, thread_id: i64, pending_id: i64, kind: &str, payload: &serde_json::Value) -> ServiceResult<()> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let text = if kind == "permission" { permission_summary(payload) } else { payload.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string() };
    let mut choices = normalize_choices(Some(payload));
    if kind == "permission" && crate::services::form_view::is_plan(payload) {
        choices = crate::services::form_view::PLAN_CHOICES.iter().map(|(id, label, _)| Choice { id: (*id).into(), label: (*label).into(), said: None }).collect();
    } else if kind == "permission" {
        let always = always_said(payload);
        choices = vec![
            Choice { id: "allow".into(), label: shown!("Allow").into(), said: None },
            Choice { id: ALLOW_ALWAYS.into(), label: always.text.clone(), said: Some(always) },
            Choice { id: "deny".into(), label: shown!("Deny").into(), said: None },
        ];
    }
    let item = NewItem {
        kind: kind.into(),
        short: crate::services::items::short_of(&text),
        text,
        topic_id: Some(thread.topic_id),
        thread_id: Some(thread_id),
        blocking: true,
        choices_json: (!choices.is_empty()).then(|| serde_json::to_string(&choices).unwrap_or_default()),
        allow_other: payload.get("allow_other").and_then(|v| v.as_bool()).unwrap_or(true),
        pending_id: Some(pending_id),
        cmd: (kind == "permission").then(|| payload.pointer("/tool_input/command").and_then(|c| c.as_str()).map(str::to_string)).flatten(),
        ..Default::default()
    };
    crate::services::items::create(state, item).await?;
    if let Some(row) = q::get(&state.pool, pending_id).await?
        && let Some(answer) = row.answer_json.as_deref().filter(|_| row.answered.is_some())
    {
        // The answer can land before the item exists, so this close may be the only one.
        let stored: Value = serde_json::from_str(answer).map_err(|e| ServiceError::Internal(e.to_string()))?;
        let gone = if stored.get("overtaken").is_some() { Some(OVERTAKEN_LINE) } else { stored.get("expired").or(stored.get("withdrawn")).map(|_| shown!("closed")) };
        let line = match gone {
            Some(line) => line.to_string(),
            None => answered_line(kind, payload, &serde_json::from_value(stored).map_err(|e| ServiceError::Internal(e.to_string()))?),
        };
        close_for_pending(state, pending_id, &line, By::Person).await?;
    }
    Ok(())
}

pub async fn close_for_pending(state: &AppState, pending_id: i64, line: &str, by: By) -> ServiceResult<()> {
    if let Some(item) = items_q::by_pending(&state.pool, pending_id).await? {
        items_q::close(&state.pool, item.id, line, false, by, now_ms()).await?;
        if let Some(row) = items_q::get(&state.pool, item.id).await? {
            crate::services::items::publish(state, row).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn the_persons_question_answer_holds_only_their_choice_and_words() {
        let p = json!({"text": "Which db?", "choices": [{"id": "sqlite", "label": "SQLite"}]});
        let a = AnswerIn { allow: None, choice: Some("sqlite".into()), text: Some("because".into()), answers: None };
        assert_eq!(question_answer_text(12, &p, &a), "Answer to question #12: SQLite / because");
        assert_eq!(question_context(12, &p), "Question #12 was: \"Which db?\"");
    }

    #[test]
    fn a_closed_forms_answers_are_numbered_and_its_questions_stay_in_the_context() {
        let p = json!({"questions": [{"question": "Pick a color?"}, {"question": "Fruits?"}]});
        let answers: BTreeMap<String, String> = [("Pick a color?".to_string(), "Blue".to_string()), ("Fruits?".to_string(), "Apple, Pear".to_string())].into();
        let (paste, context) = form_answers_paste(7, &p, &AnswerIn { answers: Some(answers), ..Default::default() });
        assert_eq!(paste.as_deref(), Some("Answers to question #7: 1: Blue; 2: Apple, Pear"));
        assert_eq!(context, "Question #7 was a form:\n1. Pick a color?\n2. Fruits?");
        let (paste, context) = form_answers_paste(7, &p, &AnswerIn { text: Some("let's talk".into()), ..Default::default() });
        assert_eq!(paste, None);
        assert!(context.ends_with("The person did not pick answers: let's talk"));
    }

    #[test]
    fn ask_user_question_becomes_a_form_answered_through_updated_input() {
        let qs = json!([{"question": "Pick a color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}], "multiSelect": false}, {"question": "Fruits?", "header": "Fruit", "options": [{"label": "Apple"}, {"label": "Pear"}], "multiSelect": true}]);
        let form = ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": qs}})).unwrap();
        assert_eq!(form["text"], "2 questions: Color, Fruit");
        assert_eq!(form["questions"], qs);
        assert!(ask_form(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).is_none());
        assert!(ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": []}})).is_none());
        let answers: BTreeMap<String, String> = [("Pick a color?".to_string(), "Blue".to_string()), ("Fruits?".to_string(), "Apple, Pear".to_string())].into();
        let d = form_decision(&form, &AnswerIn { answers: Some(answers), ..Default::default() });
        assert!(d.allow);
        let v = decision_json(&d);
        assert_eq!(v["updated_input"]["questions"], qs);
        assert_eq!(v["updated_input"]["answers"]["Fruits?"], "Apple, Pear");
        let declined = form_decision(&form, &AnswerIn { text: Some("let's talk".into()), ..Default::default() });
        assert!(!declined.allow && declined.message.unwrap().contains("let's talk"));
    }

    #[test]
    fn permission_summary_prefers_description_then_short_command() {
        let with = json!({"tool_name": "Bash", "tool_input": {"command": "ls", "description": "List files"}});
        assert_eq!(permission_summary(&with), "List files");
        let long = "x".repeat(100);
        let without = json!({"tool_name": "Bash", "tool_input": {"command": long}});
        assert_eq!(permission_summary(&without), format!("Run Bash: {}", "x".repeat(60)));
        assert_eq!(permission_summary(&json!({"tool_name": "PowerShell", "tool_input": {"command": "dir"}})), "Run PowerShell: dir");
        assert_eq!(permission_summary(&json!({"tool_name": "Write", "tool_input": {"file_path": "/a/b"}})), "Use Write: /a/b");
    }

    #[test]
    fn choices_accept_strings_and_objects() {
        let d = json!({"choices": ["a", {"id": "b", "label": "Bee"}, {"label": "c"}, 5]});
        assert_eq!(normalize_choices(Some(&d)), vec![Choice { id: "a".into(), label: "a".into(), said: None }, Choice { id: "b".into(), label: "Bee".into(), said: None }, Choice { id: "c".into(), label: "c".into(), said: None }]);
        assert!(normalize_choices(None).is_empty());
    }

    #[test]
    fn allow_always_uses_the_suggestions_or_an_exact_bash_rule() {
        let with = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}], "behavior": "allow", "destination": "session"}]});
        assert_eq!(always_rules(&with)[0]["rules"][0]["ruleContent"], "ls:*");
        let local = json!({"tool_name": "Bash", "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}], "behavior": "allow", "destination": "localSettings"}]});
        assert_eq!(always_rules(&local)[0]["destination"], "session");
        let others = json!({"tool_name": "Bash", "permission_suggestions": [{"type": "addDirectories", "directories": ["/tmp"], "destination": "userSettings"}, {"type": "setMode", "mode": "acceptEdits", "destination": "projectSettings"}, {"type": "removeRules", "rules": [], "behavior": "deny", "destination": "localSettings"}]});
        assert!(always_rules(&others).iter().all(|s| s["destination"] == "session"), "{:?}", always_rules(&others));
        assert_eq!(always_rules(&others)[1]["mode"], "acceptEdits");
        let bash = always_rules(&json!({"tool_name": "Bash", "tool_input": {"command": "make test"}}));
        assert_eq!(bash[0]["rules"][0]["ruleContent"], "make test");
        assert!(always_rules(&json!({"tool_name": "Write", "tool_input": {"file_path": "/x"}})).is_empty());
        let a = |c: &str| AnswerIn { allow: None, choice: Some(c.into()), text: None, answers: None };
        assert_eq!((permission_allow(&a("allow_always")), permission_allow(&a("deny")), permission_allow(&a("nope"))), (Some(true), Some(false), None));
        assert_eq!(permission_allow(&AnswerIn { allow: Some(true), choice: None, text: None, answers: None }), Some(true));
    }

    #[test]
    fn decision_shapes() {
        assert_eq!(decision_json(&Decision { allow: true, message: None, updated_permissions: vec![], updated_input: None, interrupt: false }), json!({"allow": true}));
        assert_eq!(decision_json(&Decision { allow: false, message: Some("no".into()), updated_permissions: vec![], updated_input: None, interrupt: false }), json!({"allow": false, "message": "no"}));
        let always = decision_json(&Decision { allow: true, message: None, updated_permissions: vec![json!({"type": "setMode"})], updated_input: None, interrupt: false });
        assert_eq!(always["updated_permissions"][0]["type"], "setMode");
    }
}
