use super::file::{Kind, PromptFile};
use super::question::{self, Question};
use super::rows::{self, UpdateLeft};
use super::undo::{self, UpdateCount};
use crate::AppState;
use crate::db::items as iq;
use crate::db::topics as tq;
use crate::db::update_prompts::{self as q, PromptRow};
use crate::db::update_runs as runs_q;
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSubject {
    Item,
    Topic,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateRow {
    pub subject: UpdateSubject,
    pub id: i64,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateKept {
    pub subject: UpdateSubject,
    pub id: i64,
    pub label: String,
    pub reason: String,
}

/// The last run of a prompt, with what all of its runs changed.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdateRunView {
    pub id: i64,
    pub started: i64,
    pub ended: Option<i64>,
    pub result: Option<String>,
    pub reason: Option<String>,
    /// The rows the run may touch, and of them those not settled.
    pub total: i64,
    pub left: Vec<UpdateLeft>,
    /// The rows left as they are on purpose, with the agent's reason.
    pub kept: Vec<UpdateKept>,
    pub changes: Vec<UpdateCount>,
    /// The changes not undone.
    pub standing: i64,
    pub undone: Option<i64>,
}

/// Why an accepted or running prompt does not move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateWaits {
    Other,
    Usage,
    Network,
    You,
}

/// One card; when this build no longer has the file, only the title and the state are filled.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpdatePromptView {
    pub id: String,
    pub title: String,
    pub why: String,
    pub state: String,
    pub thread_id: Option<i64>,
    pub item_id: Option<i64>,
    /// What the question finds now while the card waits for an answer, else what it found at first.
    pub found: i64,
    pub subject: Option<UpdateSubject>,
    pub may_change: Vec<Kind>,
    pub condition: String,
    pub never_touches: String,
    pub model: String,
    pub effort: String,
    pub prompt: String,
    pub words: Option<String>,
    pub waits: Option<UpdateWaits>,
    pub run: Option<UpdateRunView>,
}

impl UpdateSubject {
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateSubject::Item => "item",
            UpdateSubject::Topic => "topic",
        }
    }
}

pub fn subject_of(question: &Question) -> UpdateSubject {
    match question {
        Question::Items(_) => UpdateSubject::Item,
        Question::Topics(_) => UpdateSubject::Topic,
    }
}

fn file_of<'a>(state: &'a AppState, id: &str) -> Option<&'a PromptFile> {
    state.update_prompts.iter().find(|f| f.front.id == id)
}

async fn kept(state: &AppState, prompt_id: &str) -> ServiceResult<Vec<UpdateKept>> {
    let mut out = Vec::new();
    for row in runs_q::reviewed(&state.pool, prompt_id).await? {
        let (subject, label) = if row.subject == UpdateSubject::Item.as_str() {
            (UpdateSubject::Item, iq::get(&state.pool, row.subject_id).await?.map(|i| i.short))
        } else {
            (UpdateSubject::Topic, tq::get_topic(&state.pool, row.subject_id).await?.map(|t| t.name))
        };
        out.push(UpdateKept { subject, id: row.subject_id, label: label.unwrap_or_default(), reason: row.reason });
    }
    Ok(out)
}

async fn run_of(state: &AppState, prompt_id: &str) -> ServiceResult<Option<UpdateRunView>> {
    let runs = runs_q::of_prompt(&state.pool, prompt_id).await?;
    let Some(last) = runs.last() else { return Ok(None) };
    let applied = undo::applied_of(state, &runs).await?;
    let left = match file_of(state, prompt_id) {
        Some(_) => rows::left(state, last).await?,
        None => Vec::new(),
    };
    Ok(Some(UpdateRunView {
        id: last.id,
        started: last.started,
        ended: last.ended,
        result: last.result.clone(),
        reason: last.reason.clone(),
        total: runs_q::row_count(&state.pool, last.id).await?,
        left,
        kept: kept(state, prompt_id).await?,
        changes: undo::count_by_action(&applied),
        standing: applied.iter().filter(|r| r.undone.is_none()).count() as i64,
        undone: last.undone,
    }))
}

async fn of(state: &AppState, row: PromptRow) -> ServiceResult<UpdatePromptView> {
    let file = file_of(state, &row.id);
    let found = match file {
        Some(file) if matches!(row.state.as_str(), "offered" | "later") => question::rows(state, &file.front.when, row.seen).await?.len() as i64,
        _ => row.found,
    };
    let text = |part: fn(&PromptFile) -> &str| file.map(part).unwrap_or_default().to_string();
    let run = run_of(state, &row.id).await?;
    let waits = super::run::waits(state, &row).await?;
    let skipped_after_undo = row.state == "skipped" && run.as_ref().is_some_and(|r| r.undone.is_some());
    Ok(UpdatePromptView {
        why: text(|f| &f.front.why),
        never_touches: text(|f| &f.front.never_touches),
        condition: text(|f| &f.front.condition),
        model: text(|f| &f.front.model),
        effort: text(|f| &f.front.effort),
        prompt: text(|f| f.body),
        subject: file.map(|f| subject_of(&f.front.when)),
        may_change: file.map(|f| f.front.may_change.clone()).unwrap_or_default(),
        id: row.id,
        title: row.title,
        state: if skipped_after_undo { "undone".to_string() } else { row.state },
        thread_id: row.thread_id,
        item_id: row.item_id,
        found,
        words: row.words,
        waits,
        run,
    })
}

pub async fn list(state: &AppState) -> ServiceResult<Vec<UpdatePromptView>> {
    let mut out = Vec::new();
    for row in q::all(&state.pool).await? {
        if !matches!(row.state.as_str(), "unneeded" | "replaced") {
            out.push(of(state, row).await?);
        }
    }
    Ok(out)
}

pub async fn one(state: &AppState, id: &str) -> ServiceResult<UpdatePromptView> {
    of(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

/// What the question of a prompt finds now.
pub async fn rows(state: &AppState, id: &str) -> ServiceResult<Vec<UpdateRow>> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    let file = file_of(state, &row.id).ok_or_else(|| ServiceError::Conflict(super::card::GONE.into()))?;
    let subject = subject_of(&file.front.when);
    Ok(question::rows(state, &file.front.when, row.seen).await?.into_iter().map(|r| UpdateRow { subject, id: r.id, label: r.label }).collect())
}
