use super::handle_of;
use crate::AppState;
use crate::db::agent_runs::{self as q, RunRow};
use crate::db::{now_ms, topics as topics_q};
use crate::engine::claude_code::subagents;
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_rules::AgentRules;
use nier_runner::fit::{Machine, Rules, Running, Verdict, Waiting, Why, decide};
use nier_runner::forecast::{Forecast, forecast};
use std::io;

pub trait Memory: Send + Sync {
    /// Total and available, in bytes.
    fn memory(&self) -> io::Result<(u64, u64)>;
    fn used_by(&self, pid: u32) -> io::Result<u64>;
}

pub struct System;

impl Memory for System {
    fn memory(&self) -> io::Result<(u64, u64)> {
        crate::platform::memory::memory()
    }

    fn used_by(&self, pid: u32) -> io::Result<u64> {
        crate::platform::memory::used_by(pid)
    }
}

/// What the runner's library is given: no reserve and no count of its own, so only memory makes a run wait.
const RULES: Rules = Rules { reserve: 0, at_once: usize::MAX, pass_ms: u64::MAX };

/// `None` when one more run fits; else why it waits.
pub fn check(machine: &Machine, running: &[Running], one: Forecast, waited_ms: u64, rules: &Rules) -> Option<String> {
    let waiting = [Waiting { id: String::new(), forecast: one, waited_ms }];
    let (_, verdict) = decide(machine, running, &waiting, rules).pop()?;
    match verdict {
        Verdict::Start { .. } => None,
        Verdict::Wait(Why::Memory { needs, free }) => Some(format!("waiting for memory: needs {}, {} free", gb(needs), gb(free))),
        // The library's other reasons come with a count or a queue, except a run larger than the computer.
        Verdict::Wait(_) => Some(format!("waiting for memory: needs {}, this computer has {}", gb(one.memory), gb(machine.total))),
    }
}

fn gb(bytes: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    format!("{} GB", text.strip_suffix(".0").unwrap_or(&text))
}

/// `None` when no cap is set or none is reached.
pub fn cap(rules: &AgentRules, in_thread: usize, on_computer: usize) -> Option<String> {
    let reached = |set: Option<usize>, count: usize, name: &str| set.filter(|max| count >= *max).map(|max| format!("waiting: limit of {max} set by {name}"));
    reached(rules.max_per_conversation, in_thread, "subagents.max_per_conversation").or_else(|| reached(rules.max, on_computer, "subagents.max"))
}

/// The sub-agents at work now, Nier's and those Claude Code runs inside its own conversations.
pub async fn used(state: &AppState, thread_id: Option<i64>) -> ServiceResult<usize> {
    let mut count = q::count_running(&state.pool, thread_id).await?;
    for running in state.workers.all() {
        if thread_id.is_some_and(|t| t != running.thread_id) || !state.engine.has(&running.engine, "background") {
            continue;
        }
        let Some(session) = running.read(|s| s.session_id.clone()) else { continue };
        let Some(thread) = topics_q::get_thread(&state.pool, running.thread_id).await? else { continue };
        let Some(topic) = topics_q::get_topic(&state.pool, thread.topic_id).await? else { continue };
        let agents = subagents::list(&state.config.claude_projects_dir, std::path::Path::new(&topic.folder), &session);
        count += agents.iter().filter(|a| a.state == "running").count();
    }
    Ok(count)
}

/// Why this queued run cannot start now: a cap first, then memory.
pub(super) async fn reason(state: &AppState, run: &RunRow) -> ServiceResult<Option<String>> {
    let rules = &state.agent_rules;
    if rules.max.is_some() || rules.max_per_conversation.is_some() {
        let full = cap(rules, used(state, Some(run.thread_id)).await?, used(state, None).await?);
        if full.is_some() {
            return Ok(full);
        }
    }
    let one = one_run();
    let mut running = Vec::new();
    for other in q::live(&state.pool).await?.iter().filter(|r| r.state == "running") {
        let used = match state.engine.process(&handle_of(other)).await {
            Some(pid) => state.runs.memory.used_by(pid).map_err(unread)?,
            None => 0,
        };
        running.push(Running { forecast: one, used });
    }
    let (total, available) = state.runs.memory.memory().map_err(unread)?;
    let waited = (now_ms() - run.created).max(0) as u64;
    Ok(check(&Machine { total, available, pressed: false }, &running, one, waited, &RULES))
}

/// What a sub-agent is counted as before it runs; the library's own figure for a command never measured is sized for builds.
const UNMEASURED: u64 = 512 << 20;

fn one_run() -> Forecast {
    Forecast { memory: UNMEASURED, ..forecast(&[], &[]) }
}

fn unread(e: io::Error) -> ServiceError {
    ServiceError::Internal(format!("memory not read: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::agent_rules::parse;

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    fn said(total: u64, available: u64, running: &[u64]) -> Option<String> {
        let one = one_run();
        let running: Vec<Running> = running.iter().map(|used| Running { forecast: one, used: *used }).collect();
        let rules = Rules { reserve: 0, at_once: usize::MAX, pass_ms: u64::MAX };
        check(&Machine { total, available, pressed: false }, &running, one, 0, &rules)
    }

    #[test]
    fn a_run_waits_only_when_memory_is_short_and_says_how_short() {
        assert_eq!(said(16 * GIB, GIB, &[]), None, "a sub-agent counts as 512 MiB");
        assert_eq!(said(16 * GIB, 300 * MIB, &[]).as_deref(), Some("waiting for memory: needs 0.5 GB, 0.3 GB free"));
        assert_eq!(said(16 * GIB, 800 * MIB, &[0]).as_deref(), Some("waiting for memory: needs 0.5 GB, 0.3 GB free"));
        assert_eq!(said(16 * GIB, 800 * MIB, &[512 * MIB]), None);
        assert_eq!(said(64 * GIB, 60 * GIB, &[0; 20]), None, "no count is a limit");
        assert_eq!(said(300 * MIB, 300 * MIB, &[0]).as_deref(), Some("waiting for memory: needs 0.5 GB, this computer has 0.3 GB"));
        assert_eq!(said(300 * MIB, 300 * MIB, &[]), None, "alone on a small computer it still goes");
    }

    #[test]
    fn a_cap_counts_only_when_set_and_names_its_setting() {
        let rules = |settings: &str| parse(&format!(r#"{{"settings": {settings}}}"#)).unwrap();
        assert_eq!(cap(&rules("{}"), 1000, 1000), None);
        let mine = rules(r#"{"subagents.max_per_conversation": 2}"#);
        assert_eq!(cap(&mine, 1, 9), None);
        assert_eq!(cap(&mine, 2, 9).as_deref(), Some("waiting: limit of 2 set by subagents.max_per_conversation"));
        let all = rules(r#"{"subagents.max": 3}"#);
        assert_eq!(cap(&all, 9, 2), None);
        assert_eq!(cap(&all, 1, 3).as_deref(), Some("waiting: limit of 3 set by subagents.max"));
    }
}
