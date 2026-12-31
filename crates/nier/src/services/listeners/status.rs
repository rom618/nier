use super::input::HookCheck;
use super::{FAILS_BEFORE_FAILING, pasted, receive, secret};
use crate::AppState;
use crate::db::listeners::{self as q, Counts, ListenerRow};
use crate::db::topics::{self as tq, ThreadRow, TopicRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::item_alarm;
use crate::util::sync::lock;
use serde::Serialize;
use utoipa::ToSchema;
use crate::util::said::shown;

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Off,
    TopicPaused,
    NeedsSecret,
    OnHold,
    Failing,
    Waiting,
    Running,
    Listening,
}

#[derive(Serialize, ToSchema)]
pub struct Today {
    pub signals: i64,
    pub prompts: i64,
    pub runs: i64,
}

#[derive(Serialize, ToSchema)]
pub struct LastSignal {
    pub ts: i64,
    pub summary: String,
}

#[derive(Serialize, ToSchema)]
pub struct ListenerView {
    #[serde(flatten)]
    pub listener: ListenerRow,
    pub field_values: Option<Vec<String>>,
    pub check: Option<HookCheck>,
    /// The secret the site gave is stored.
    pub secret_set: bool,
    pub status: Status,
    /// Why signals wait.
    pub reason: Option<String>,
    pub waiting: i64,
    pub today: Today,
    pub last_signal: Option<LastSignal>,
    /// Null for a proof by address, which is a secret.
    pub local_url: Option<String>,
    pub outside_url: Option<String>,
    /// Why the port that takes webhooks from outside cannot be used.
    pub port_error: Option<String>,
}

/// What is shown of a listener: the first that matches.
pub fn status_of(row: &ListenerRow, thread: &ThreadRow, topic: &TopicRow, counts: &Counts, secret_set: bool, blocked: Option<&str>) -> Status {
    let failing = row.fails >= FAILS_BEFORE_FAILING || row.effect == "command" && counts.run_failed;
    if row.off_by.is_some() {
        Status::Off
    } else if thread.state == "paused" || topic.state != "active" {
        Status::TopicPaused
    } else if row.proof.as_deref() == Some("pasted") && !secret_set {
        Status::NeedsSecret
    } else if row.held_by.is_some() {
        Status::OnHold
    } else if failing {
        Status::Failing
    } else if blocked.is_some() {
        Status::Waiting
    } else if counts.busy > 0 {
        Status::Running
    } else {
        Status::Listening
    }
}

/// Why a prompt that waits cannot go now.
async fn blocked(state: &AppState, thread: &ThreadRow, now: i64) -> ServiceResult<Option<&'static str>> {
    let Some(target) = item_alarm::target_thread(state, thread.topic_id, Some(thread.id)).await? else { return Ok(None) };
    if item_alarm::occupied(state, &target).await? {
        return Ok(Some(shown!("The agent is busy")));
    }
    if !crate::services::warming::wake_allowed(state, &target.engine, now) {
        return Ok(Some(shown!("Offline or quota reached")));
    }
    let failed = lock(&state.wake_failures).get(&target.id).is_some_and(|at| now - at < item_alarm::RETRY_MS);
    Ok(failed.then_some(shown!("The last send failed; next try within an hour")))
}

pub async fn view(state: &AppState, mut row: ListenerRow) -> ServiceResult<ListenerView> {
    receive::latest(state, &mut row);
    let now = now_ms();
    let thread = tq::get_thread(&state.pool, row.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = tq::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let counts = q::counts(&state.pool, row.id, now).await?;
    let blocked = if counts.waiting > 0 && row.effect == "prompt" { blocked(state, &thread, now).await? } else { None };
    let secret_set = pasted::stored(state, &row)?;
    let status = status_of(&row, &thread, &topic, &counts, secret_set, blocked);
    let path = row.hook_id.as_deref().filter(|_| row.proof.as_deref() != Some("address")).map(|id| format!("/hook/{id}"));
    let outside = q::hook_address(&state.pool).await?;
    let check = row.check_header.clone().zip(row.check_kind.clone()).map(|(header, kind)| HookCheck { header, kind, text: row.check_text.clone() });
    Ok(ListenerView {
        field_values: row.field_values.as_deref().and_then(|v| serde_json::from_str(v).ok()),
        status,
        check,
        secret_set,
        reason: blocked.filter(|_| status == Status::Waiting).map(str::to_string),
        waiting: counts.waiting,
        today: Today { signals: counts.signals, prompts: counts.prompts, runs: counts.runs },
        last_signal: counts.last_ts.zip(counts.last_summary).map(|(ts, summary)| LastSignal { ts, summary }),
        local_url: path.as_ref().map(|p| format!("{}{p}", secret::local_base(state))),
        outside_url: outside.zip(path).map(|(url, p)| format!("{url}{p}")),
        port_error: state.hook_port.error().filter(|_| row.source == "webhook"),
        listener: row,
    })
}
