use crate::services::proposals::ApplyOut;
use crate::util::said::{Said, said};
use crate::util::said::shown;
use crate::AppState;
use crate::db::items::{self as q, By, ItemRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::item_answers::deliver_answer;
use crate::services::items::{ItemAnswer, ItemResult, ItemView, deliver_now, publish, view};
use crate::services::listeners::propose;
use crate::services::message::check_length;
use crate::services::model::item::Choice;
use crate::services::pending::{self, AnswerIn};
use crate::services::routing;

pub async fn answer(state: &AppState, id: i64, a: ItemAnswer, session: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.state != "open" {
        return Err(ServiceError::Conflict(shown!("item is not open; undo it first").into()));
    }
    let also = a.also.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if let Some(also) = also {
        if !item.blocking || matches!(item.kind.as_str(), "permission" | "script") {
            return Err(ServiceError::BadRequest(shown!("also goes with the answer of a blocking question or to-do").into()));
        }
        check_length(also)?;
    }
    if let Some(pending_id) = item.pending_id {
        let body = if item.kind == "permission" {
            let allow = match a.choice.as_deref() {
                Some("allow") | Some("allow_always") => true,
                Some("deny") => false,
                other => crate::services::form_view::plan_allows(other).ok_or_else(|| ServiceError::BadRequest(shown!("choice must be allow, allow_always or deny (a plan: accept_edits, manual or keep_planning)").into()))?,
            };
            AnswerIn { allow: Some(allow), choice: a.choice.clone(), text: a.note.clone(), answers: None }
        } else {
            AnswerIn { allow: None, choice: a.choice.clone(), text: a.note.clone(), answers: a.answers.clone() }
        };
        pending::answer_with_also(state, pending_id, body, also, session).await?;
        let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
        return view(state, row).await;
    }
    if item.kind == "route" {
        return answer_route(state, item, &a).await;
    }
    if a.choice.as_deref() == Some("accept") && propose::is(&item) {
        return accept_listener(state, item, a.note.as_deref(), also).await;
    }
    if a.choice.as_deref() == Some("accept") && crate::services::proposals::applies(&item) {
        return accept_proposal(state, item).await;
    }
    let choices: Vec<Choice> = item.choices_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    if let Some(c) = &a.choice
        && !choices.is_empty()
        && !item.allow_other
        && !choices.iter().any(|x| &x.id == c)
    {
        return Err(ServiceError::BadRequest(shown!("choice is not one of the offered ones").into()));
    }
    if a.choice.is_none() && a.note.is_none() {
        return Err(ServiceError::BadRequest(shown!("choice or note is required").into()));
    }
    if item.blocking {
        state.disk.ensure_room()?;
    }
    if !q::select_with_also(&state.pool, id, a.choice.as_deref(), a.note.as_deref(), also, now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("item is not open").into()));
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.blocking && let Some(topic_id) = row.topic_id {
        deliver_answer(state, topic_id, row).await?;
    } else {
        let r = publish(state, row).await?;
        return Ok(r);
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    view(state, row).await
}

/// A listener the person accepts is made at once, and the agent gets the answer as to any blocking question.
async fn accept_listener(state: &AppState, item: ItemRow, note: Option<&str>, also: Option<&str>) -> ServiceResult<ItemView> {
    state.disk.ensure_room()?;
    // First, and atomic: two clicks cannot make two listeners.
    if !q::select_with_also(&state.pool, item.id, Some("accept"), note, also, now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    if let Err(e) = crate::services::proposals::apply(state, &item, false).await {
        q::undo(&state.pool, item.id, now_ms()).await?;
        return Err(e);
    }
    let row = q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?;
    if let Some(topic_id) = row.topic_id {
        deliver_answer(state, topic_id, row).await?;
    }
    view(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

async fn accept_proposal(state: &AppState, item: ItemRow) -> ServiceResult<ItemView> {
    let mut out = crate::services::proposals::apply(state, &item, false).await?;
    if let (Some(slot), Some(topic_id)) = (crate::services::proposals::slot_of(&item), out.topic_id) {
        match crate::services::slots::place(state, topic_id, slot).await {
            Ok(_) => summarize(&mut out, |then| said!("{then}, in slot {slot}", then = then, slot = slot)),
            Err(e) => summarize(&mut out, |then| said!("{then} (slot {slot} not set: {error})", then = then, slot = slot, error = e.to_string())),
        }
    }
    let result = ItemResult { summary: out.summary.clone(), said: out.said.clone(), name: out.name.clone(), topic_id: out.topic_id, thread_id: out.thread_id, created: out.created, event_id: None };
    let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let line = said!("applied: {summary}", summary = summary_said(&out));
    if !q::close_with_result(&state.pool, item.id, &line.text, &json, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("item is not open").into()));
    }
    q::say_closed(&state.pool, item.id, &line).await?;
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

async fn answer_route(state: &AppState, item: ItemRow, a: &ItemAnswer) -> ServiceResult<ItemView> {
    match a.choice.as_deref() {
        Some("dismiss") => {
            if !q::close_with_result(&state.pool, item.id, shown!("not sent"), "null", By::Person, now_ms()).await? {
                return Err(ServiceError::Conflict(shown!("item is not open").into()));
            }
        }
        Some("send") if item.what.as_deref() == Some(crate::services::notes::NOTE) => crate::services::notes::keep(state, &item, a.topic_id, a.text.as_deref()).await?,
        Some("send") => {
            let out = routing::send(state, &item, a.topic_id, a.text.as_deref()).await?;
            let result = ItemResult { summary: format!("sent to {}", out.name), said: None, name: Some(out.name.clone()), topic_id: Some(out.topic_id), thread_id: Some(out.thread_id), created: out.created, event_id: Some(out.event_id) };
            let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
            q::close_with_result(&state.pool, item.id, &result.summary, &json, By::Person, now_ms()).await?;
            q::say_closed(&state.pool, item.id, &said!("sent to {name}", name = out.name)).await?;
        }
        _ => return Err(ServiceError::BadRequest(shown!("choice must be send or dismiss").into())),
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

fn summary_said(out: &ApplyOut) -> Said {
    out.said.clone().unwrap_or_else(|| Said::words(out.summary.clone()))
}

fn summarize(out: &mut ApplyOut, with: impl FnOnce(Said) -> Said) {
    let said = with(summary_said(out));
    (out.summary, out.said) = (said.text.clone(), Some(said));
}

pub async fn preview(state: &AppState, id: i64) -> ServiceResult<Said> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.kind != "proposal" {
        return Err(ServiceError::BadRequest(shown!("only a proposal has a preview").into()));
    }
    if !crate::services::proposals::applies(&item) {
        return Ok(Said::fixed(shown!("this older proposal has nothing Nier applies; accepting tells the agent")));
    }
    let summary = summary_said(&crate::services::proposals::apply(state, &item, true).await?);
    Ok(match crate::services::proposals::slot_of(&item) {
        Some(slot) => said!("{summary}, and puts it in slot {slot}", summary = summary, slot = slot),
        None => summary,
    })
}

pub async fn undo(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.state != "open" && item.choice.as_deref() == Some("accept") && propose::is(&item) {
        return Err(ServiceError::Conflict("remove it in Listeners".into()));
    }
    if !q::undo(&state.pool, id, now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("item was already sent or is not selected").into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn dismiss(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.pending_id.is_some() {
        return Err(ServiceError::Conflict(shown!("a worker waits for this item; answer it").into()));
    }
    if item.kind == "script" && item.state == "open" {
        return dismiss_script(state, item, "the user chose not to run it now; do not run it yourself".into()).await;
    }
    if !q::dismiss(&state.pool, id, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("item is already closed").into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

pub(crate) async fn dismiss_script(state: &AppState, item: ItemRow, note: String) -> ServiceResult<ItemView> {
    if item.ran() {
        return Err(ServiceError::Conflict(shown!("the script ran or is running").into()));
    }
    if !q::select(&state.pool, item.id, Some("not run"), Some(&note), now_ms()).await? {
        return Err(ServiceError::Conflict(shown!("item is already closed").into()));
    }
    let row = q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?;
    let delivered = match row.topic_id {
        Some(t) => deliver_now(state, t, vec![row]).await.is_ok(),
        None => false,
    };
    if !delivered {
        q::dismiss(&state.pool, item.id, By::Person, now_ms()).await?;
        tracing::warn!(item_id = item.id, "script dismissal could not be delivered to the agent");
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn close_by_agent(state: &AppState, topic_id: i64, item_id: i64, text: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, item_id).await?.filter(|r| r.topic_id == Some(topic_id));
    let Some(item) = item else {
        return Err(ServiceError::BadRequest(shown!("no such item in this topic").into()));
    };
    let question = item.kind == "question";
    let script = item.kind == "script";
    if script && item.run_state.as_deref() == Some("running") {
        return Err(ServiceError::Conflict(shown!("the script is running").into()));
    }
    if script && item.ran() {
        return Err(ServiceError::BadRequest(shown!("a script that ran is closed by the user, not the agent").into()));
    }
    if item.kind != "later" && item.kind != "check" && !script && !(question && item.thread_id.is_some()) {
        return Err(ServiceError::BadRequest(format!("a {} item is closed by the user, not the agent", item.kind)));
    }
    if let Some(file) = &item.source_file {
        if crate::services::items::source_line_open(file, item.source_text.as_deref()) {
            return Err(ServiceError::Forbidden(format!("item {item_id} is a TODO line imported from {file}, still open there; tick or remove the line in that file (the next import closes nothing by itself), or tell the user it looks done")));
        }
    }
    if item.state != "open" {
        if question {
            return view(state, item).await;
        }
        return Err(ServiceError::Conflict(shown!("item is not open").into()));
    }
    if let (true, Some(pending_id)) = (question, item.pending_id)
        && !pending::withdraw(state, pending_id, text).await?
    {
        return view(state, item).await;
    }
    let line = if question || script { said!("withdrawn by the agent: {text}", text = text) } else { said!("done by the agent: {text}", text = text) };
    q::close(&state.pool, item_id, &line.text, false, By::Agent, now_ms()).await?;
    q::say_closed(&state.pool, item_id, &line).await?;
    publish(state, q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?).await
}
