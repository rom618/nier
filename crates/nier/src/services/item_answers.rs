//! The answers to blocking items: several in a row make one message, and none is left unsent.
use crate::AppState;
use crate::db::items::{self as q, ItemRow};
use crate::db::{answers as answers_q, events as events_q, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{claim, deliver_now, is_answer, publish, results_parts};
use crate::services::message::message_parts;
use std::collections::BTreeMap;
use std::time::Duration;

/// How long an answer waits for the next one, and its request for the delivery.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

pub async fn deliver_answer(state: &AppState, topic_id: i64, row: ItemRow) -> ServiceResult<()> {
    let thread = (topic_id, row.thread_id);
    let number = state.lanes.answered(thread);
    let more = row.kind == "question" && row.also.is_none() && q::open_of_kind(&state.pool, topic_id, "question").await?.iter().any(|r| r.state == "open" && is_answer(r) && r.thread_id == row.thread_id);
    if !more {
        let id = row.id;
        // A failure is logged by the delivery, and the sweep sends again.
        let _ = tokio::time::timeout(ANSWER_WAIT, send_answers(state, thread)).await;
        if let Some(row) = q::get(&state.pool, id).await?.filter(|r| r.state == "selected") {
            publish(state, row).await?;
        }
        return Ok(());
    }
    publish(state, row).await?;
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(ANSWER_WAIT).await;
        if state.lanes.latest_answer(thread) == number {
            let _ = send_answers(&state, thread).await;
        }
    });
    Ok(())
}

async fn send_answers(state: &AppState, (topic_id, thread_id): (i64, Option<i64>)) -> ServiceResult<usize> {
    let rows = q::outbox(&state.pool, topic_id).await?.into_iter().filter(|r| is_answer(r) && r.thread_id == thread_id).collect();
    deliver_now(state, topic_id, rows).await
}

/// Sends the answers stored so long ago that whatever was to send them did not.
pub async fn sweep_answers(state: &AppState, now: i64) -> ServiceResult<()> {
    let cutoff = now - state.config.undelivered_secs * 1000;
    let mut waiting: BTreeMap<(i64, Option<i64>), Vec<ItemRow>> = BTreeMap::new();
    for r in q::list(&state.pool, None, Some(true), false).await?.into_iter().filter(|r| r.state == "selected" && is_answer(r)) {
        if let Some(topic_id) = r.topic_id {
            waiting.entry((topic_id, r.thread_id)).or_default().push(r);
        }
    }
    for ((topic_id, thread_id), rows) in waiting {
        if rows.iter().any(|r| r.updated > cutoff) || !takes_messages(state, topic_id, thread_id).await? {
            continue;
        }
        let state = state.clone();
        tokio::spawn(async move { deliver_now(&state, topic_id, rows).await });
    }
    Ok(())
}

async fn takes_messages(state: &AppState, topic_id: i64, thread_id: Option<i64>) -> ServiceResult<bool> {
    let left = |s: &str| matches!(s, "paused" | "done" | "archived");
    if topics_q::get_topic(&state.pool, topic_id).await?.is_none_or(|t| left(&t.state)) {
        return Ok(false);
    }
    let Some(thread_id) = thread_id else { return Ok(true) };
    let catching_up = state.workers.get(thread_id).is_some_and(|r| r.read(|s| s.catching_up()));
    Ok(!catching_up && topics_q::get_thread(&state.pool, thread_id).await?.is_some_and(|t| !t.archived && !left(&t.state)))
}

/// What a failed message sends again, and the items that closes: its answers only as far as nothing sent them since.
pub async fn retried(state: &AppState, thread_id: i64, event_id: i64, text: &str, stored: Option<&str>) -> ServiceResult<(String, Option<Vec<ItemRow>>)> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let carried = answers_q::carried_by(&state.pool, thread_id, event_id).await?;
    let rows = q::outbox(&state.pool, thread.topic_id).await?.into_iter().filter(|r| carried.contains(&r.id)).collect();
    let mut claimed = claim(state, rows).await?;
    let sent = if claimed.rows.len() == carried.len() {
        stored.unwrap_or(text).to_string()
    } else {
        let (answers, ran) = results_parts(&claimed.rows);
        let sent = message_parts(text, answers.as_deref(), ran.as_deref().into_iter().collect::<Vec<_>>().as_slice());
        events_q::set_sent_text(&state.pool, event_id, &sent).await?;
        sent
    };
    let rows = std::mem::take(&mut claimed.rows);
    Ok((sent, (!rows.is_empty()).then_some(rows)))
}
