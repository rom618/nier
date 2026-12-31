//! One Undo per prompt: every standing change of its runs, newest first.

use crate::util::said::shown;
use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::items as iq;
use crate::db::topics as tq;
use crate::db::update_prompts as q;
use crate::db::update_runs::{self as runs_q, RunRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::change_log::{After, PERSON_ACTOR, actor_of};
use crate::services::item_change::{self, ItemSnap};
use crate::services::{info_change, topic_change};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateChange {
    pub applied_id: i64,
    pub summary: String,
    pub undone: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateCount {
    pub action: String,
    pub count: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChanger {
    You,
    Agent,
    Unknown,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateRefusal {
    pub what: String,
    /// Who changed it since, or null when it was refused for another reason, then said by `why`.
    pub by: Option<UpdateChanger>,
    pub why: String,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct UpdateUndoOut {
    pub dry_run: bool,
    pub undone: Vec<String>,
    /// The same changes, counted by action.
    pub changes: Vec<UpdateCount>,
    pub refused: Vec<UpdateRefusal>,
}

/// Every change of these runs, newest first.
pub async fn applied_of(state: &AppState, runs: &[RunRow]) -> ServiceResult<Vec<AppliedRow>> {
    let mut out = Vec::new();
    for run in runs {
        out.extend(aq::applied_of_actor(&state.pool, &actor_of(run.id)).await?);
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.id));
    Ok(out)
}

pub fn count_by_action<'a>(rows: impl IntoIterator<Item = &'a AppliedRow>) -> Vec<UpdateCount> {
    let mut out: Vec<UpdateCount> = Vec::new();
    for row in rows {
        match out.iter_mut().find(|c| c.action == row.action) {
            Some(c) => c.count += 1,
            None => out.push(UpdateCount { action: row.action.clone(), count: 1 }),
        }
    }
    out
}

fn summary(row: &AppliedRow) -> ServiceResult<String> {
    Ok(after_of(row)?.summary)
}

/// A line of the card's list of changes: a closed or handed over task goes without the number the record keeps.
fn listed(row: &AppliedRow) -> ServiceResult<String> {
    if !matches!(row.action.as_str(), "item_close" | "item_owner") {
        return summary(row);
    }
    let task = item_change::written(row)?;
    Ok(match row.action.as_str() {
        "item_close" => format!("Closed: {}", task.short),
        _ if task.owner == iq::Owner::Agent.as_str() => format!("Given to the agent: {}", task.short),
        _ => format!("Given to you: {}", task.short),
    })
}

/// What a change is about: a task, or a topic.
fn subject(row: &AppliedRow) -> (bool, Option<String>) {
    let item = row.action.starts_with("item_");
    (item, if item { row.target.clone() } else { row.topic_id.map(|t| t.to_string()) })
}

async fn name_of(state: &AppState, row: &AppliedRow) -> ServiceResult<String> {
    let (item, id) = subject(row);
    let id = id.and_then(|id| id.parse::<i64>().ok());
    let name = match id {
        Some(id) if item => iq::get(&state.pool, id).await?.map(|i| i.short),
        Some(id) => tq::get_topic(&state.pool, id).await?.map(|t| t.name),
        None => None,
    };
    match name {
        Some(name) => Ok(name),
        None => summary(row),
    }
}

fn after_of(row: &AppliedRow) -> ServiceResult<After> {
    serde_json::from_str(&row.after_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))
}

fn actor_kind(actor: &str) -> UpdateChanger {
    match actor {
        PERSON_ACTOR => UpdateChanger::You,
        a if a.starts_with("agent:") => UpdateChanger::Agent,
        _ => UpdateChanger::Unknown,
    }
}

fn fields_of(change: &AppliedRow) -> ServiceResult<Vec<String>> {
    Ok(info_change::changes_of(change)?.into_iter().map(|c| c.field).collect())
}

/// The standing lines written after this one that its undo waits for: the same task, the same field of a topic, or a topic both moved.
async fn after_it(state: &AppState, change: &AppliedRow) -> ServiceResult<Vec<AppliedRow>> {
    let touched = after_of(change)?.touched;
    let mut out = Vec::new();
    for later in aq::standing_after(&state.pool, change.id).await? {
        let same_task = change.action.starts_with("item_") && later.action.starts_with("item_") && later.target == change.target;
        let same_field = change.action == info_change::ACTION && later.action == change.action && later.topic_id == change.topic_id && fields_of(&later)?.iter().any(|f| fields_of(change).is_ok_and(|mine| mine.contains(f)));
        if same_task || same_field || after_of(&later)?.touched.iter().any(|t| touched.contains(t)) {
            out.push(later);
        }
    }
    Ok(out)
}

/// Who changed what this change wrote: the change log when it says so, else the closer an item records; None when nothing was changed.
async fn changed_by(state: &AppState, change: &AppliedRow) -> ServiceResult<Option<UpdateChanger>> {
    if let Some(later) = after_it(state, change).await?.first() {
        return Ok(Some(actor_kind(&later.actor)));
    }
    if change.action.starts_with("item_") {
        let written = item_change::written(change)?;
        let Some(item) = iq::get(&state.pool, written.id).await? else { return Ok(None) };
        let now = ItemSnap::of(&item);
        let closer = (now.state != written.state || now.closed_by != written.closed_by).then_some(now.closed_by.as_deref()).flatten();
        return Ok((now != written).then(|| match closer {
            _ if now.state == "selected" => UpdateChanger::You,
            Some("person") => UpdateChanger::You,
            Some("agent") => UpdateChanger::Agent,
            _ => UpdateChanger::Unknown,
        }));
    }
    if change.action == info_change::ACTION {
        let Some(topic) = tq::get_topic(&state.pool, change.topic_id.unwrap_or_default()).await? else { return Ok(None) };
        let differs: Vec<String> = info_change::changes_of(change)?.into_iter().filter(|c| info_change::field(&topic, &c.field) != c.after.as_ref()).map(|c| c.field).collect();
        // Every agent change of a goal or notes is logged, so an unlogged one is the person's; a docs page is also set by the import.
        return Ok((!differs.is_empty()).then(|| if differs.iter().all(|f| f != "doc_page") { UpdateChanger::You } else { UpdateChanger::Unknown }));
    }
    Ok(None)
}

pub async fn changes(state: &AppState, id: &str) -> ServiceResult<Vec<UpdateChange>> {
    q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    let runs = runs_q::of_prompt(&state.pool, id).await?;
    applied_of(state, &runs).await?.into_iter().map(|r| Ok(UpdateChange { applied_id: r.id, summary: listed(&r)?, undone: r.undone.is_some() })).collect()
}

pub async fn undo(state: &AppState, id: &str, dry_run: bool) -> ServiceResult<UpdateUndoOut> {
    let _one = state.update_tick.lock().await;
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    let runs = runs_q::of_prompt(&state.pool, id).await?;
    if runs.iter().any(|r| r.ended.is_none()) {
        return Err(ServiceError::Conflict(shown!("the update is running: stop it first").into()));
    }
    let standing: Vec<AppliedRow> = applied_of(state, &runs).await?.into_iter().filter(|r| r.undone.is_none()).collect();
    if standing.is_empty() {
        return Err(ServiceError::Conflict(shown!("there is nothing to undo").into()));
    }
    let mut out = UpdateUndoOut { dry_run, ..Default::default() };
    let mut undone = Vec::new();
    let mut verdicts: HashMap<i64, bool> = HashMap::new();
    let mut listed = HashSet::new();
    for change in &standing {
        // A preview cannot try a change that waits for others of this undo: it passes when they all do.
        let waited: Option<Vec<bool>> = if dry_run { after_it(state, change).await?.iter().map(|b| verdicts.get(&b.id).copied()).collect() } else { None };
        let passes = match waited.filter(|w| !w.is_empty()) {
            Some(waited) => waited.iter().all(|passed| *passed),
            None => match topic_change::undo(state, change.id, dry_run).await {
                Ok(_) => true,
                Err(e) if e.status().is_client_error() => {
                    if listed.insert(subject(change)) {
                        let why = e.to_string().trim_end_matches("; undo refused").to_string();
                        out.refused.push(UpdateRefusal { what: name_of(state, change).await?, by: changed_by(state, change).await?, why });
                    }
                    false
                }
                Err(e) => return Err(e),
            },
        };
        verdicts.insert(change.id, passes);
        if passes {
            out.undone.push(summary(change)?);
            undone.push(change);
        }
    }
    out.changes = count_by_action(undone.iter().copied());
    if !dry_run {
        runs_q::delete_reviewed(&state.pool, id).await?;
        if undone.len() == standing.len() {
            runs_q::set_undone(&state.pool, id, now_ms()).await?;
            if q::move_state(&state.pool, id, &row.state, "skipped", None).await? {
                super::card::show(state, row.item_id, "skipped").await?;
            }
        }
        state.bus.send(crate::services::stream::StreamMsg::Topics);
    }
    Ok(out)
}
