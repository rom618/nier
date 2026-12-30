//! What Chat sent to topics by its route cards, and where each message stands now.

use crate::AppState;
use crate::db::dispatches as q;
use crate::db::events as events_q;
use crate::db::topics as tq;
use crate::engine::INTERRUPT_NOTICE;
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::format_utc;
use crate::util::text::short_of;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

const LISTED: i64 = 20;
const AT_START: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DispatchState {
    NotDelivered,
    Waiting,
    Working,
    /// Nier saw the turn that got the message end.
    Finished,
    /// There is an answer, and Nier did not see whether the turn ended with it.
    Answered,
    NoAnswer,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Dispatch {
    pub topic_id: i64,
    pub topic: String,
    pub thread_id: i64,
    pub event_id: i64,
    /// The first line of the message sent.
    pub message: String,
    pub sent_at: i64,
    pub private: bool,
    pub state: DispatchState,
    /// The first line of the last answer of the turn that got the message, once it is finished or answered.
    pub answer: Option<String>,
    /// The person had the topic in front of them after the latest of this: the screen leaves it out.
    pub seen: bool,
}

pub async fn list(state: &AppState) -> ServiceResult<Vec<Dispatch>> {
    let mut out = Vec::new();
    for event_id in q::sent(&state.pool, LISTED).await? {
        out.extend(one(state, event_id).await?);
    }
    Ok(out)
}

/// `None` once the message is no longer in a conversation: rewound, withdrawn or gone.
async fn one(state: &AppState, event_id: i64) -> ServiceResult<Option<Dispatch>> {
    let Some(at) = events_q::get(&state.pool, event_id).await? else { return Ok(None) };
    let Some(sent) = events_q::live_user_text(&state.pool, at.thread_id, event_id).await? else { return Ok(None) };
    let thread = tq::get_thread(&state.pool, sent.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = tq::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let body: Value = serde_json::from_str(&sent.body_json).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let turn = q::turn_of(&state.pool, sent.thread_id, sent.seq, INTERRUPT_NOTICE).await?;
    let waiting = !turn.closed && tq::glance_rows(&state.pool, &[topic.id]).await?.iter().any(|r| r.thread_id == Some(thread.id) && r.blocked);
    let working = !turn.closed && !waiting && at_work(state, thread.id).await?;
    let ended = !turn.closed && !turn.interrupted && state.workers.get(thread.id).is_some_and(|w| w.read(|s| !s.turn_open));
    let stands = if body["delivery"] == "failed" {
        DispatchState::NotDelivered
    } else if waiting {
        DispatchState::Waiting
    } else if working {
        DispatchState::Working
    } else if turn.answer.is_none() {
        DispatchState::NoAnswer
    } else if ended {
        DispatchState::Finished
    } else {
        DispatchState::Answered
    };
    let answered = matches!(stands, DispatchState::Finished | DispatchState::Answered);
    let news = match stands {
        DispatchState::Finished | DispatchState::Answered => turn.last_ts,
        DispatchState::Waiting => q::waiting_since(&state.pool, thread.id).await?.unwrap_or(sent.ts),
        _ => sent.ts,
    };
    let seen = q::visited(&state.pool, topic.id).await?.is_some_and(|visit| visit >= news);
    Ok(Some(Dispatch {
        topic_id: topic.id,
        topic: topic.name,
        thread_id: thread.id,
        event_id,
        message: short_of(body["text"].as_str().unwrap_or_default()),
        sent_at: sent.ts,
        private: topic.private,
        state: stands,
        answer: turn.answer.filter(|_| answered).map(|a| short_of(&a)),
        seen,
    }))
}

/// A turn, or work the turn left in the background.
async fn at_work(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    let Some(running) = state.workers.get(thread_id) else { return Ok(false) };
    if running.read(|s| s.working) {
        return Ok(true);
    }
    let agents = crate::services::subagents::list(state, thread_id).await?;
    Ok(agents.iter().any(|a| a.background && a.state == "running"))
}

/// One line as Chat reads it; a private topic's says nothing of what happened there.
fn line(d: &Dispatch) -> String {
    let sent = format!("#{} {}: {} (sent {})", d.topic_id, d.topic, d.message, format_utc(d.sent_at));
    if d.private {
        return sent;
    }
    let stands = match d.state {
        DispatchState::NotDelivered => "not delivered",
        DispatchState::Waiting => "waiting for you",
        DispatchState::Working => "working",
        DispatchState::Finished => "finished",
        DispatchState::Answered => "answered",
        DispatchState::NoAnswer => "no answer yet",
    };
    match &d.answer {
        Some(answer) => format!("{sent} - {stands}: \"{answer}\""),
        None => format!("{sent} - {stands}"),
    }
}

pub async fn lines(state: &AppState) -> ServiceResult<Vec<String>> {
    Ok(list(state).await?.iter().map(line).collect())
}

pub async fn unfinished_lines(state: &AppState) -> ServiceResult<Vec<String>> {
    Ok(list(state).await?.iter().filter(|d| !matches!(d.state, DispatchState::Finished | DispatchState::Answered)).take(AT_START).map(line).collect())
}
