use super::Started;
use super::start::{self, Conversation};
use crate::AppState;
use crate::db::agent_runs::{self as q, RunRow};
use crate::db::now_ms;
use crate::engine::profile::probe::EngineState;
use crate::engine::profile::profile;
use crate::engine::{Access, EngineEventKind, EngineKind};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_rules::{Need, need};
use crate::services::models as engine_models;
use crate::services::run_view::network_of;
use crate::util::text::clip_bytes_cut;
use std::time::Duration;
use tokio::time::Instant;

const WAIT_MAX_SECS: u64 = 45;
/// The most a title or a failure's text takes in what the agent reads.
const HEAD_BYTES: usize = 500;
const WAIT_POLL: Duration = Duration::from_millis(200);

/// The assistant text after the last user line: what the run answers.
pub(super) async fn answer_of(state: &AppState, id: i64) -> ServiceResult<String> {
    let mut said = Vec::new();
    for event in q::events(&state.pool, id).await? {
        match event.kind {
            EngineEventKind::UserText { .. } => said.clear(),
            EngineEventKind::AssistantText { text, .. } => said.push(text),
            _ => {}
        }
    }
    Ok(said.join("\n\n"))
}

pub(super) fn title_of(run: &RunRow) -> String {
    let label = EngineKind::parse(&run.engine).map_or(run.engine.as_str(), |k| profile(k).label);
    let reported = run.reported_model.as_ref().filter(|m| **m != run.model).map(|m| format!(", answered by {m}")).unwrap_or_default();
    let network = run.applied_network.map(|on| format!(", {}", network_words(on))).unwrap_or_default();
    let managed = run.managed_profile.as_ref().map(|name| format!(", {label}'s managed profile \"{name}\"{network}")).unwrap_or_default();
    format!("sub-agent {} \"{}\" ({label}, {}{reported}{managed})", run.id, clip_bytes_cut(&run.title, HEAD_BYTES), run.model)
}

/// One finished run as the agent reads it.
pub(super) fn result_of(run: &RunRow, answer: &str) -> String {
    let end = match run.state.as_str() {
        "failed" => format!("failed ({}): {}", run.fail_kind.as_deref().unwrap_or("other"), clip_bytes_cut(run.fail_text.as_deref().unwrap_or(""), HEAD_BYTES)),
        "stopped" => "stopped by the person".to_string(),
        other => other.to_string(),
    };
    let answer = if answer.is_empty() { String::new() } else { format!("\n{answer}") };
    format!("{}: {end}{answer}", title_of(run))
}

/// What `agent_start` answers.
pub async fn started(state: &AppState, thread_id: i64, started: &Started) -> ServiceResult<String> {
    let run = super::owned(state, thread_id, started.id).await?;
    let network = network_of(&run).map(|on| format!(", {}", network_words(on))).unwrap_or_default();
    Ok(format!("{}\nAccess {}{network}. Its result comes to you when it ends: go on with your work, or end your turn if there is nothing else to do.", at_work(&run), started.access.as_str()))
}

fn network_words(on: bool) -> &'static str {
    if on { "network on" } else { "no network" }
}

fn at_work(run: &RunRow) -> String {
    let how = run.wait_text.as_ref().map(|why| format!("{}, {why}", run.state)).unwrap_or_else(|| run.state.clone());
    format!("{}: {how}", title_of(run))
}

fn wait_time(seconds: u64) -> Duration {
    Duration::from_secs(seconds.min(WAIT_MAX_SECS))
}

fn is_live(run: &RunRow) -> bool {
    run.state == "queued" || run.state == "running"
}

async fn asked(state: &AppState, thread_id: i64, ids: Option<&[i64]>) -> ServiceResult<Vec<RunRow>> {
    let mut runs = q::of_thread(&state.pool, thread_id).await?;
    let Some(ids) = ids else { return Ok(runs) };
    if let Some(unknown) = ids.iter().find(|id| !runs.iter().any(|r| r.id == **id)) {
        return Err(ServiceError::BadRequest(format!("sub-agent {unknown} is not found in this conversation")));
    }
    runs.retain(|r| ids.contains(&r.id));
    Ok(runs)
}

/// Returns as soon as there is a result not given yet, or nothing asked is at work, or the time is up.
pub async fn wait(state: &AppState, thread_id: i64, ids: Option<Vec<i64>>, seconds: u64) -> ServiceResult<String> {
    let until = Instant::now() + wait_time(seconds);
    let runs = loop {
        let runs = asked(state, thread_id, ids.as_deref()).await?;
        let fresh = runs.iter().any(|r| !is_live(r) && r.given_at.is_none());
        if fresh || !runs.iter().any(is_live) || Instant::now() >= until {
            break runs;
        }
        tokio::time::sleep(WAIT_POLL).await;
    };
    let fresh: Vec<i64> = runs.iter().filter(|r| !is_live(r)).map(|r| r.id).collect();
    let taken = q::take_results(&state.pool, thread_id, Some(&fresh), now_ms()).await?;
    let finished: Vec<&RunRow> = if ids.is_some() { runs.iter().filter(|r| !is_live(r)).collect() } else { taken.iter().collect() };
    let mut parts = Vec::new();
    for run in finished {
        parts.push(result_of(run, &answer_of(state, run.id).await?));
    }
    parts.extend(runs.iter().filter(|r| is_live(r)).map(at_work));
    Ok(if parts.is_empty() { "no sub-agent result is waiting".into() } else { parts.join("\n\n") })
}

async fn engine_part(state: &AppState, asking: &Conversation, kind: EngineKind) -> ServiceResult<String> {
    let p = profile(kind);
    let head = format!("{} (engine \"{}\")", p.label, p.id);
    let highest = match start::highest(state, asking, kind) {
        Ok(highest) => highest,
        Err(why) => return Ok(format!("{head}: {why}")),
    };
    let ready = match engine_models::state(state, kind, false).await {
        EngineState::NotInstalled => return Ok(format!("{head}: not installed on this computer")),
        EngineState::SignedOut { how } => return Ok(format!("{head}: signed out, the person must sign in with `{how}`")),
        EngineState::Ready => "ready".to_string(),
        EngineState::Unknown { why } => format!("state unknown: {why}"),
    };
    let list = match engine_models::list(state, p.id, false).await {
        Ok(list) => list,
        Err(why) => return Ok(format!("{head}: {why}")),
    };
    let (parent, agreed) = start::agreed_so_far(state, asking).await?;
    let rules = &state.agent_rules;
    let access = if engine_models::full_only(state, kind).await {
        let cannot = if highest == Access::Full { "" } else { ", which this conversation cannot give" };
        format!("{} on this computer only runs with its managed profile: `full` only{cannot}", p.label)
    } else {
        let network = if rules.network { "network on request" } else { "no network below full" };
        format!("highest access from here: {}; {network}", highest.as_str())
    };
    let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
    let mut lines = vec![format!("{head}: {ready}"), format!("  models: {}", ids.join(", ")), format!("  efforts: {}", p.efforts.join(", ")), format!("  {access}")];
    let ask: Vec<&str> = ids.iter().copied().filter(|m| need(rules, &parent, kind, m, &agreed) != Need::Nothing).collect();
    if !ask.is_empty() {
        lines.push(format!("  ask the person first (then pass their words in user_words): {}", ask.join(", ")));
    }
    for role in rules.roles.iter().filter(|r| r.engine == kind) {
        let effort = role.effort.as_ref().map(|e| format!(", effort {e}")).unwrap_or_default();
        lines.push(format!("  role {}: {}{effort}. {}", role.name, role.model, role.purpose));
    }
    Ok(lines.join("\n"))
}

/// What `agent_models` answers: each engine the rules allow, or the one asked for.
pub async fn models(state: &AppState, thread_id: i64, engine: Option<&str>) -> ServiceResult<String> {
    let asking = start::conversation(state, thread_id).await?;
    let asked = engine.map(|e| EngineKind::parse(e).ok_or_else(|| ServiceError::BadRequest(format!("{e} is not an engine")))).transpose()?;
    let rules = &state.agent_rules;
    let mut parts = Vec::new();
    for kind in EngineKind::ALL.into_iter().filter(|k| rules.engines.contains(k) && asked.is_none_or(|a| a == *k)) {
        parts.push(engine_part(state, &asking, kind).await?);
    }
    for (set, per) in [(rules.max_per_conversation, "per conversation (subagents.max_per_conversation)"), (rules.max, "on this computer (subagents.max)")] {
        parts.extend(set.map(|n| format!("The settings set a limit of {n} {per}; more wait their turn.")));
    }
    if !rules.guide.is_empty() {
        parts.push(rules.guide.clone());
    }
    Ok(parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_cut_to_what_an_engine_lets_a_tool_call_take() {
        assert_eq!([0, 30, 45, 600].map(|s| wait_time(s).as_secs()), [0, 30, 45, 45]);
    }
}
