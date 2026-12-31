use axum::http::StatusCode;
use crate::util::said::said;
use crate::util::said::shown;
use crate::AppState;
use crate::db::slots as q;
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::stream::StreamMsg;
use serde::Serialize;
use utoipa::ToSchema;

pub const SLOT_COUNT: usize = 20;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SlotsView {
    pub slots: Vec<Option<i64>>,
    pub pinned: Vec<bool>,
}

pub async fn get(state: &AppState) -> ServiceResult<SlotsView> {
    let rows = q::all(&state.pool).await?;
    Ok(SlotsView { slots: rows.iter().map(|r| r.1).collect(), pinned: rows.iter().map(|r| r.2).collect() })
}

async fn publish(state: &AppState) -> ServiceResult<SlotsView> {
    let v = get(state).await?;
    state.bus.send(StreamMsg::Slots { slots: v.slots.clone(), pinned: v.pinned.clone() });
    Ok(v)
}

pub async fn ensure_slot(state: &AppState, topic_id: i64) -> ServiceResult<()> {
    if crate::services::run_topic::is_run_topic(state, topic_id).await || crate::db::topics::get_topic(&state.pool, topic_id).await?.is_some_and(|t| t.kind == "chat") {
        return Ok(());
    }
    if q::assign_first_free(&state.pool, topic_id).await?.is_some() {
        publish(state).await?;
    }
    Ok(())
}

pub async fn put(state: &AppState, slots: Vec<Option<i64>>) -> ServiceResult<SlotsView> {
    if slots.len() != SLOT_COUNT {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("slots must have {slot_count} entries", slot_count = SLOT_COUNT)));
    }
    let mut seen = std::collections::HashSet::new();
    for t in slots.iter().flatten() {
        if !seen.insert(*t) {
            return Err(ServiceError::BadRequest(shown!("a topic can sit in one slot only").into()));
        }
        if topics_q::get_topic(&state.pool, *t).await?.is_none() {
            return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("topic {t} does not exist", t = t)));
        }
    }
    let current = q::all(&state.pool).await?;
    for (i, (_, topic, pinned)) in current.iter().enumerate() {
        if *pinned && slots[i] != *topic {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("slot {slot} is pinned", slot = i + 1)));
        }
    }
    q::replace(&state.pool, &slots).await?;
    publish(state).await
}

pub async fn place(state: &AppState, topic_id: i64, slot: i64) -> ServiceResult<SlotsView> {
    if !(1..=SLOT_COUNT as i64).contains(&slot) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("slot must be 1 to {slot_count}", slot_count = SLOT_COUNT)));
    }
    let current = q::all(&state.pool).await?;
    let i = slot as usize - 1;
    if current[i].2 && current[i].1 != Some(topic_id) {
        return Err(ServiceError::Told(StatusCode::CONFLICT, said!("slot {slot} is pinned", slot = slot)));
    }
    let mut slots: Vec<Option<i64>> = current.iter().map(|r| r.1).collect();
    if let Some(j) = slots.iter().position(|t| *t == Some(topic_id)) {
        if current[j].2 && j != i {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("the topic is pinned in slot {slot}", slot = j + 1)));
        }
        slots[j] = slots[i];
    }
    slots[i] = Some(topic_id);
    put(state, slots).await
}

pub async fn pin(state: &AppState, slot: i64, pinned: bool) -> ServiceResult<SlotsView> {
    if !(1..=SLOT_COUNT as i64).contains(&slot) {
        return Err(ServiceError::NotFound);
    }
    let current = q::all(&state.pool).await?;
    if pinned && current[slot as usize - 1].1.is_none() {
        return Err(ServiceError::Conflict(shown!("an empty slot cannot be pinned").into()));
    }
    q::set_pinned(&state.pool, slot, pinned).await?;
    publish(state).await
}

pub async fn release(state: &AppState, topic_id: i64) -> ServiceResult<()> {
    q::clear_topic(&state.pool, topic_id).await?;
    publish(state).await?;
    Ok(())
}

pub async fn changed(state: &AppState) -> ServiceResult<()> {
    publish(state).await?;
    Ok(())
}

pub async fn hand_over(state: &AppState, from: i64, to: i64) -> ServiceResult<()> {
    q::hand_over(&state.pool, from, to).await?;
    publish(state).await?;
    Ok(())
}
