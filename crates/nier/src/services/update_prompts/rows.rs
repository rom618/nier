//! The rows of a run: written when it starts, and what of them is left.

use super::question;
use super::file::Kind;
use super::limits::Gate;
use super::view::{UpdateSubject, subject_of};
use crate::AppState;
use crate::db::update_prompts as q;
use crate::db::update_runs::{self as runs_q, RunRow};
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use utoipa::ToSchema;

pub const REASON_MAX_CHARS: usize = 300;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateLeft {
    pub subject: UpdateSubject,
    pub id: i64,
    pub label: String,
    pub topic_id: Option<i64>,
}

/// The one test of a run, for the agent and for the check after it: still answering the `done` question (else `when`), listed by the run, and not left on purpose.
pub async fn left(state: &AppState, run: &RunRow) -> ServiceResult<Vec<UpdateLeft>> {
    let file = state.update_prompts.iter().find(|f| f.front.id == run.prompt_id).ok_or_else(|| ServiceError::Conflict(super::card::GONE.into()))?;
    let prompt = q::get(&state.pool, &run.prompt_id).await?.ok_or(ServiceError::NotFound)?;
    let asked = file.front.done.as_ref().unwrap_or(&file.front.when);
    let subject = subject_of(asked);
    let listed = runs_q::row_ids(&state.pool, run.id, subject.as_str()).await?;
    let reviewed: Vec<i64> = runs_q::reviewed(&state.pool, &run.prompt_id).await?.into_iter().filter(|r| r.subject == subject.as_str()).map(|r| r.subject_id).collect();
    let answers = question::rows(state, asked, prompt.seen).await?;
    Ok(answers.into_iter().filter(|r| listed.contains(&r.id) && !reviewed.contains(&r.id)).map(|r| UpdateLeft { subject, id: r.id, label: r.label, topic_id: r.topic_id }).collect())
}

async fn open_run(state: &AppState, gate: &Gate) -> ServiceResult<RunRow> {
    let run = match gate {
        Gate::Run(id) => runs_q::get(&state.pool, *id).await?,
        _ => None,
    };
    run.ok_or_else(|| ServiceError::Forbidden("only the agent of a running update calls this".into()))
}

#[derive(Serialize, ToSchema)]
pub struct UpdateLeftOut {
    pub run: i64,
    pub prompt: String,
    pub may_change: Vec<Kind>,
    pub total: i64,
    pub reviewed: i64,
    pub left: Vec<UpdateLeft>,
}

/// What the agent of the open run reads.
pub async fn report(state: &AppState, gate: &Gate) -> ServiceResult<UpdateLeftOut> {
    let run = open_run(state, gate).await?;
    let may_change = state.update_prompts.iter().find(|f| f.front.id == run.prompt_id).map(|f| f.front.may_change.clone()).unwrap_or_default();
    let left = left(state, &run).await?;
    let total = runs_q::row_count(&state.pool, run.id).await?;
    let reviewed = runs_q::reviewed(&state.pool, &run.prompt_id).await?.len() as i64;
    Ok(UpdateLeftOut { run: run.id, prompt: run.prompt_id, may_change, total, reviewed, left })
}

/// Leaves a row of the run as it is, with the reason the person reads; again replaces the reason.
pub async fn reviewed(state: &AppState, gate: &Gate, subject: UpdateSubject, id: i64, reason: &str, dry_run: bool) -> ServiceResult<usize> {
    let run = &open_run(state, gate).await?;
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > REASON_MAX_CHARS {
        return Err(ServiceError::BadRequest(format!("reason must be 1 to {REASON_MAX_CHARS} characters")));
    }
    if !runs_q::has_row(&state.pool, run.id, subject.as_str(), id).await? {
        return Err(ServiceError::Forbidden("not a row of this run".into()));
    }
    if dry_run {
        return Ok(left(state, run).await?.len());
    }
    runs_q::set_reviewed(&state.pool, run, subject.as_str(), id, reason, crate::db::now_ms()).await?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    Ok(left(state, run).await?.len())
}
