//! What the listener tools answer, in the words the agent reads; it only ever sees its own conversation's listeners.
use super::status::{Status, view};
use super::{Actor, Switch, switch, text, verify};
use crate::AppState;
use crate::db::listeners::deliver::Signal;
use crate::db::listeners::{self as q, ListenerRow, agent as aq};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};

/// Signals told in one call: more would not fit in the lines of one message.
const MOST_AT_ONCE: usize = 100;

fn counted(n: i64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub async fn own(state: &AppState, thread_id: i64, id: i64) -> ServiceResult<Option<ListenerRow>> {
    Ok(q::get(&state.pool, id).await?.filter(|row| row.thread_id == thread_id))
}

fn listens_for(row: &ListenerRow) -> String {
    let target = row.target.as_deref().unwrap_or_default();
    match row.source.as_str() {
        "command" => format!("the command, run every {} min: {target}", row.every_min.unwrap_or_default()),
        "file" => format!("the file {target}"),
        _ => {
            let values: Vec<String> = row.field_values.as_deref().and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
            let only = row.field.as_deref().map(|field| format!(", when {field} is {}", values.join(" or "))).unwrap_or_default();
            format!("a webhook{only} (proof: {})", row.proof.as_deref().unwrap_or_default())
        }
    }
}

async fn described(state: &AppState, row: ListenerRow) -> ServiceResult<String> {
    let listens = listens_for(&row);
    let does = if row.effect == "command" { "runs" } else { "sends the prompt" };
    let with = if row.effect == "prompt" && row.source != "file" { if row.with_text { "\n  you read what is received" } else { "\n  you do not read what is received" } } else { "" };
    let shown = view(state, row).await?;
    let status = serde_json::to_value(shown.status).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let status = status.as_str().unwrap_or_default().replace('_', " ");
    let waiting = match shown.waiting {
        0 => String::new(),
        n => format!(", {n} waiting"),
    };
    let reason = shown.reason.filter(|_| shown.status == Status::Waiting).map(|r| format!(" ({r})")).unwrap_or_default();
    let done = if shown.listener.effect == "command" { counted(shown.today.runs, "run") } else { counted(shown.today.prompts, "prompt") };
    let call = shown.listener.last_call_note.as_deref().map(|note| format!("\n  last call: {}", text::clean_outside(verify::without_names(note)))).unwrap_or_default();
    Ok(format!("#{} \"{}\"\n  listens for: {listens}\n  {does}: {}{with}\n  status: {status}{waiting}{reason}\n  today: {}, {done}{call}", shown.listener.id, shown.listener.name, shown.listener.effect_text, counted(shown.today.signals, "signal")))
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let mut out = Vec::new();
    for row in q::of_thread(&state.pool, thread_id).await? {
        out.push(described(state, row).await?);
    }
    Ok(if out.is_empty() { "This conversation has no listener. listener_propose asks the user for one.".into() } else { out.join("\n\n") })
}

/// How many of `rows` one call tells: within the text of one message, always one at least.
fn fitting(rows: &[Signal], with_text: bool) -> usize {
    let mut left = text::TEXT_IN_ALL;
    let told = rows.iter().take_while(|row| {
        let body = row.body.as_deref().filter(|_| with_text).map_or(0, |b| b.chars().count().min(text::TEXT_PER_SIGNAL));
        let chars = body + row.summary.chars().count();
        let fits = chars <= left;
        left = left.saturating_sub(chars);
        fits
    });
    told.count().max(1).min(rows.len())
}

/// The waiting signals, which are then never sent; a listener that runs a command keeps them for it.
pub async fn read(state: &AppState, row: &ListenerRow) -> ServiceResult<String> {
    let waiting = q::counts(&state.pool, row.id, now_ms()).await?.waiting;
    let mut rows = aq::waiting(&state.pool, row.id, MOST_AT_ONCE as i64).await?;
    rows.truncate(fitting(&rows, row.with_text));
    let prompts = row.effect == "prompt";
    if prompts {
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let marked = aq::read(&state.pool, row.id, &ids, row.lost, now_ms()).await?;
        rows.retain(|r| marked.contains(&r.id));
        super::publish(state, row.thread_id).await?;
    }
    if rows.is_empty() {
        return Ok("No signal is waiting.".into());
    }
    let mut out = format!("Listener \"{}\" (#{}): {}, oldest first.\n", text::clean_outside(&row.name), row.id, counted(rows.len() as i64, "waiting signal"));
    out.push_str(&text::signals_text(&rows, row.with_text, text::TEXT_IN_ALL, true)?);
    if prompts && row.lost > 0 {
        out.push_str(&format!("{} older not kept.\n", row.lost));
    }
    let more = waiting - rows.len() as i64;
    if more > 0 && prompts {
        out.push_str(&format!("{more} more: call again.\n"));
    } else if more > 0 {
        out.push_str(&format!("{more} more. They all still go to the command.\n"));
    }
    Ok(out)
}

/// One signal whole, whatever became of it; it is not changed.
pub async fn read_one(state: &AppState, row: &ListenerRow, signal_id: i64) -> ServiceResult<Option<String>> {
    if !row.with_text {
        return Err(ServiceError::Forbidden("the user did not tick this".into()));
    }
    aq::one(&state.pool, row.id, signal_id).await?.map(|signal| text::whole(&signal)).transpose()
}

fn forbidden(why: &str) -> ServiceError {
    ServiceError::Forbidden(why.into())
}

/// Holds, resumes or stops. What the person held, turned off or made stays theirs.
pub async fn set(state: &AppState, row: &ListenerRow, to: &str) -> ServiceResult<String> {
    let id = row.id;
    let off = row.off_by.is_some();
    let by_person = row.held_by.as_deref() == Some("person");
    let (change, said) = match to {
        "hold" if off => return Err(forbidden("it is off; only the user turns it on again")),
        "hold" if by_person => return Ok(format!("Listener #{id} is already on hold, by the user.")),
        "hold" => (Switch::Hold, "is on hold: its signals are kept, nothing is sent or run."),
        "resume" if off => return Err(forbidden("it is off; only the user turns it on again")),
        "resume" if by_person => return Err(forbidden("the user held it: only they resume it")),
        "resume" if row.held_by.is_none() => return Ok(format!("Listener #{id} is not on hold.")),
        "resume" => (Switch::On, "listens again; what waited goes now."),
        "stop" if row.made_by != "agent" => return Err(forbidden("the user made it: only they turn it off or remove it. You can hold it")),
        "stop" if off => return Ok(format!("Listener #{id} is already off.")),
        "stop" => (Switch::Off, "is off: it no longer listens."),
        _ => return Err(ServiceError::BadRequest("to must be hold, resume or stop".into())),
    };
    switch(state, id, change, Actor::Agent).await?;
    Ok(format!("Listener #{id} {said}"))
}
