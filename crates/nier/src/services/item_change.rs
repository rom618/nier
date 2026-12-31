use axum::http::StatusCode;
use crate::util::said::{shown};
use crate::util::said::said;
use crate::util::said::Said;
use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::items::{self as iq, ItemRow};
pub use crate::db::items::ItemSnap;
use crate::db::now_ms;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items;
use crate::services::change_log::{after_json, run_of};
use crate::services::item_wait;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct ItemRecord {
    before: Option<ItemSnap>,
    after: ItemSnap,
}

/// The line of a change, in the transaction that made it.
pub async fn record(conn: &mut crate::db::Conn, action: &str, before: Option<&ItemRow>, after: &ItemRow, summary: &Said, actor: &str) -> ServiceResult<i64> {
    let rec = ItemRecord { before: before.map(ItemSnap::of), after: ItemSnap::of(after) };
    let touched = match before {
        Some(b) if b.topic_id != after.topic_id => b.topic_id.into_iter().chain(after.topic_id).collect(),
        _ => Vec::new(),
    };
    let before_json = serde_json::to_string(&rec).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = after_json(summary, touched)?;
    let target = after.id.to_string();
    Ok(aq::insert_applied_in(conn, &aq::NewApplied { proposal_id: None, action, topic_id: after.topic_id, target: Some(&target), before_json: &before_json, after_json: &after_json, actor, now: now_ms() }).await?)
}

/// The item as this change wrote it.
pub fn written(row: &AppliedRow) -> ServiceResult<ItemSnap> {
    let rec: ItemRecord = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    Ok(rec.after.upgraded())
}

fn changed_since(id: i64) -> ServiceError {
    ServiceError::Told(StatusCode::CONFLICT, said!("item {id} changed since; undo refused", id = id))
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<Said>) -> ServiceResult<()> {
    let mut rec: ItemRecord = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    rec.after = rec.after.upgraded();
    rec.before = rec.before.map(ItemSnap::upgraded);
    let id = rec.after.id;
    let target = id.to_string();
    for later in aq::standing_after(&state.pool, row.id).await? {
        if later.action.starts_with("item_") && later.target.as_deref() == Some(target.as_str()) {
            return Err(ServiceError::Told(StatusCode::CONFLICT, said!("change {change} on item {id} stands; undo it first", change = later.id, id = id)));
        }
    }
    let current = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if ItemSnap::of(&current) != rec.after {
        return Err(changed_since(id));
    }
    let back = match (row.action.as_str(), rec.before) {
        ("item_add", _) => ItemSnap { state: "dismissed".into(), closed_by: Some("agent".into()), ..rec.after.clone() },
        (_, Some(before)) => before,
        (_, None) => return Err(ServiceError::Internal("applied record has no earlier state".into())),
    };
    match row.action.as_str() {
        "item_add" => changes.push(said!("withdraw item {id}: {short}", id = id, short = current.short)),
        "item_close" => changes.push(said!("reopen item {id}: {short}", id = id, short = current.short)),
        "item_reopen" => changes.push(said!("close item {id} again as before", id = id)),
        "item_update" => {
            if back.text != current.text {
                changes.push(said!("set item {id} text back", id = id));
            }
            if (back.not_before, &back.after) != (current.not_before, &current.after()) {
                changes.push(said!("set item {id} wait back", id = id));
            }
            if back.topic_id != current.topic_id {
                let name = match back.topic_id {
                    Some(t) => Said::words(tq::get_topic(&state.pool, t).await?.map(|t| t.name).ok_or(ServiceError::NotFound)?),
                    None => Said::fixed(shown!("no topic")),
                };
                changes.push(said!("move item {id} back to {name}", id = id, name = name));
            }
        }
        "item_owner" => {
            let who = Said::fixed(if back.owner == "agent" { shown!("the agent") } else { shown!("the user") });
            changes.push(said!("give item {id} back to {who}", id = id, who = who));
        }
        other => return Err(ServiceError::Internal(format!("unknown item action {other}"))),
    }
    if dry_run {
        return Ok(());
    }
    let quiet = run_of(&row.actor).is_some() && back.not_before.is_none_or(|at| at <= now_ms()) && crate::db::item_links::rows(&state.pool, &back.after).await?.iter().all(item_wait::is_over);
    if !iq::restore_snap(&state.pool, &rec.after, &back, quiet, now_ms()).await? {
        return Err(changed_since(id));
    }
    if row.action == "item_close" && run_of(&row.actor).is_some() {
        crate::db::item_wake::release_waiting_on(&state.pool, id, current.updated).await?;
    }
    let restored = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, restored).await?;
    Ok(())
}
