//! What an agent asks to add or change, put to the person as one question; only their Accept makes it.
use super::input::{self, HookCheck, ListenerIn};
use super::{Actor, create, update};
use crate::AppState;
use crate::db::items::{self as iq, By, ItemRow, NewItem};
use crate::db::listeners::ListenerRow;
use crate::db::now_ms;
use crate::db::topics::ThreadRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::{items, pending};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use crate::util::said::{said, shown};

pub const VERB: &str = "propose-listener";

/// What the question holds: a new listener, or one as it was and as it would be.
#[derive(Serialize, Deserialize)]
pub struct Proposal {
    pub id: Option<i64>,
    /// When the rule that would change was agreed to.
    pub agreed_at: Option<i64>,
    pub before: Option<ListenerIn>,
    pub now: ListenerIn,
}

/// The rule of a stored listener, as it was asked for.
pub fn input_of(row: &ListenerRow) -> ListenerIn {
    ListenerIn {
        name: row.name.clone(),
        source: row.source.clone(),
        target: row.target.clone(),
        every_min: row.every_min,
        field: row.field.clone(),
        field_values: row.field_values.as_deref().and_then(|v| serde_json::from_str(v).ok()),
        effect: row.effect.clone(),
        effect_text: row.effect_text.clone(),
        with_text: row.with_text,
        proof: row.proof.clone(),
        check: row.check_header.clone().zip(row.check_kind.clone()).map(|(header, kind)| HookCheck { header, kind, text: row.check_text.clone() }),
    }
}

fn data_of(item: &ItemRow) -> Option<Value> {
    let body: Value = serde_json::from_str(item.body.as_deref()?).ok()?;
    (item.kind == "proposal" && body["verb"] == VERB).then(|| body["data"].clone())
}

pub fn is(item: &ItemRow) -> bool {
    data_of(item).is_some()
}

fn refused(why: &str) -> ServiceError {
    ServiceError::BadRequest(why.into())
}

/// The fields asked for, over those of the listener to change: an absent one keeps its value.
fn merged(asked: &Map<String, Value>, current: Option<&ListenerRow>) -> ServiceResult<ListenerIn> {
    let was = current.map(input_of);
    let mut fields = match &was {
        Some(was) => json!(was),
        None => json!({"name": "", "source": "", "effect": "", "effect_text": "", "with_text": false}),
    };
    let source = asked.get("source").and_then(Value::as_str);
    let moved = was.as_ref().is_some_and(|w| source.is_some_and(|source| w.source != source));
    let proves = asked.contains_key("proof") || asked.contains_key("check");
    if !moved && proves && was.as_ref().is_some_and(|w| w.source == "webhook") {
        return Err(refused(shown!("the user changes this in the Listeners window")));
    }
    if moved && let Some(fields) = fields.as_object_mut() {
        for key in ["target", "every_min", "field", "field_values", "proof", "check"] {
            fields.remove(key);
        }
    }
    for (key, value) in asked {
        fields[key.as_str()] = value.clone();
    }
    let mut now: ListenerIn = serde_json::from_value(fields).map_err(|e| ServiceError::BadRequest(e.to_string()))?;
    if now.source == "webhook" {
        if asked.get("with_text") == Some(&json!(true)) {
            return Err(refused(shown!("the user ticks this in the Listeners window")));
        }
        now.with_text = was.as_ref().is_some_and(|w| w.source == "webhook" && w.with_text);
    }
    // As the window: the tick is offered for a prompt from a webhook or a command only.
    now.with_text &= now.effect == "prompt" && now.source != "file";
    Ok(now)
}

/// The open questions about this listener, which a new one replaces.
async fn replace_older(state: &AppState, topic_id: i64, listener_id: i64) -> ServiceResult<()> {
    for item in iq::list(&state.pool, Some(topic_id), None, false).await? {
        if item.state == "open" && data_of(&item).is_some_and(|d| d["id"] == listener_id) {
            iq::close(&state.pool, item.id, "replaced", false, By::Agent, now_ms()).await?;
            items::publish(state, iq::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await?;
        }
    }
    Ok(())
}

/// Asks the person; nothing changes before their answer. `current` is a listener of this conversation.
pub async fn ask(state: &AppState, thread: &ThreadRow, asked: &Map<String, Value>, current: Option<&ListenerRow>) -> ServiceResult<i64> {
    let now = input::check(state, &merged(asked, current)?).await?;
    let said = if current.is_some() { said!("Change listener: {name}", name = now.name) } else { said!("New listener: {name}", name = now.name) };
    let text = said.text.clone();
    let proposal = Proposal { id: current.map(|c| c.id), agreed_at: current.map(|c| c.agreed_at), before: current.map(input_of), now };
    if let Some(row) = current {
        replace_older(state, thread.topic_id, row.id).await?;
    }
    let choices = [("accept", "Accept"), ("refuse", "Refuse")].map(|(id, label)| pending::Choice { id: id.into(), label: label.into(), said: None });
    let item = NewItem {
        kind: "proposal".into(),
        short: items::short_of(&text),
        text,
        topic_id: Some(thread.topic_id),
        thread_id: Some(thread.id),
        blocking: true,
        said: Some(said),
        choices_json: Some(json!(choices).to_string()),
        body: Some(json!({"verb": VERB, "data": proposal}).to_string()),
        ..Default::default()
    };
    Ok(items::create(state, item).await?.id)
}

/// Makes what the person accepted, or with `dry_run` only says it.
pub async fn apply(state: &AppState, item: &ItemRow, data: Value, dry_run: bool) -> ServiceResult<String> {
    let proposal: Proposal = serde_json::from_value(data).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let name = &proposal.now.name;
    let Some(id) = proposal.id else {
        if !dry_run {
            let thread_id = item.thread_id.ok_or(ServiceError::NotFound)?;
            create(state, thread_id, &proposal.now, Actor::Agent).await?;
        }
        return Ok(format!("adds the listener {name}"));
    };
    if !dry_run {
        let row = crate::db::listeners::get(&state.pool, id).await?.ok_or_else(|| ServiceError::Conflict(shown!("this listener was removed").into()))?;
        if Some(row.agreed_at) != proposal.agreed_at {
            return Err(ServiceError::Conflict(shown!("it changed since; ask the agent again").into()));
        }
        // Who made it stays: what the person made is not the agent's to stop.
        let maker = if row.made_by == "agent" { Actor::Agent } else { Actor::Person };
        update(state, id, &proposal.now, maker).await?;
    }
    Ok(format!("changes the listener {name}"))
}
