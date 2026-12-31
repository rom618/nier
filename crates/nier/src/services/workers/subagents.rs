use crate::AppState;
use crate::db::{agent_runs as runs_q, topics as topics_q, transcripts as transcripts_q, workers as workers_q};
use crate::engine::EngineKind;
use crate::engine::claude_code::subagents::{self as sa, Step};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent_rules::AgentRules;
use crate::services::run_view;
use crate::services::stream::StreamMsg;
use crate::services::workers::BgShell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

pub use crate::services::model::subagent::SubAgentView;

fn view(rules: &AgentRules, thread_id: i64, s: sa::SubAgentInfo) -> SubAgentView {
    let engine = if s.by_plugin { rules.plugin_engines.get(&s.model).copied() } else { Some(EngineKind::ClaudeCode) };
    SubAgentView { engine: engine.map_or_else(String::new, |k| k.id().into()), answered_by: None, reason: None, access: None, managed_profile: None, network: None, folder: None, agreed_words: None, can_stop: false, id: format!("{thread_id}-{}", s.agent_id), thread_id, agent_type: s.kind, kind: "agent".into(), desc: s.desc, prompt: s.prompt, model: s.model, effort: s.effort, parent: s.parent.map(|p| format!("{thread_id}-{p}")), depth: s.depth, state: s.state, started: s.started, ended: s.ended, active_ms: s.active_ms, active_until: s.active_until, last_active: s.last_active, turns: s.turns, tokens: s.tokens, input_tokens: s.input_tokens, output_tokens: s.output_tokens, cache_read_tokens: s.cache_read_tokens, cache_write_tokens: s.cache_write_tokens, background: s.background, now: s.now, cut: s.cut }
}

fn orphaned(mut v: SubAgentView, session_gone: bool) -> SubAgentView {
    if session_gone && v.state == "running" {
        v.state = "failed".into();
    }
    v
}

async fn thread_cwd(state: &AppState, thread_id: i64) -> ServiceResult<(PathBuf, bool)> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    Ok((PathBuf::from(topic.folder), state.engine.has(&thread.engine, "background")))
}

async fn known_dir(state: &AppState, session: &str) -> Option<PathBuf> {
    let row = transcripts_q::find(&state.pool, crate::engine::EngineKind::ClaudeCode.id(), session, "").await.ok().flatten()?;
    if row.path.is_empty() {
        return None;
    }
    Some(sa::dir_of_transcript(&PathBuf::from(row.path))).filter(|d| d.is_dir())
}

async fn agents_of(state: &AppState, cwd: &std::path::Path, session: &str) -> Vec<sa::SubAgentInfo> {
    match known_dir(state, session).await {
        Some(dir) => sa::list_in(&dir),
        None => sa::list(&state.config.claude_projects_dir, cwd, session),
    }
}

/// The sub-agents of the conversation's newest session, the ones it can still write to, whose last record is a cut answer and that nobody stopped.
pub async fn cut(state: &AppState, thread_id: i64) -> ServiceResult<Vec<SubAgentView>> {
    let (cwd, background) = thread_cwd(state, thread_id).await?;
    let newest = if background { workers_q::sessions_for_thread(&state.pool, thread_id).await?.into_iter().next() } else { None };
    let Some(session) = newest else { return Ok(Vec::new()) };
    Ok(agents_of(state, &cwd, &session).await.into_iter().filter(|s| s.cut.is_some() && s.state != "stopped").map(|s| view(&state.agent_rules, thread_id, s)).collect())
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<SubAgentView>> {
    let (cwd, background) = thread_cwd(state, thread_id).await?;
    let mut out = Vec::new();
    let sessions = if background { workers_q::sessions_for_thread(&state.pool, thread_id).await? } else { Vec::new() };
    let live = state.workers.get(thread_id).and_then(|r| r.read(|s| s.session_id.clone()));
    for session in sessions {
        let found = agents_of(state, &cwd, &session).await;
        let gone = live.as_deref() != Some(session.as_str());
        out.extend(found.into_iter().map(|s| orphaned(view(&state.agent_rules, thread_id, s), gone)));
    }
    if let Some(running) = state.workers.get(thread_id) {
        let shells = running.read(|s| s.bg_shells.clone());
        out.extend(shells.into_iter().map(|b| shell_view(thread_id, b)));
    }
    out.extend(run_view::of_thread(&state.pool, thread_id).await?);
    out.sort_by_key(|a| a.started);
    Ok(out)
}

fn shell_view(thread_id: i64, b: BgShell) -> SubAgentView {
    SubAgentView {
        id: format!("{thread_id}-sh-{}", b.id),
        thread_id,
        agent_type: "shell".into(),
        kind: "shell".into(),
        desc: b.command,
        prompt: String::new(),
        model: String::new(),
        effort: String::new(),
        parent: None,
        depth: 0,
        state: if b.ended.is_none() { "running" } else { b.end.state() }.into(),
        started: b.started,
        ended: b.ended,
        active_ms: 0,
        active_until: None,
        last_active: 0,
        turns: 0,
        tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        background: true,
        now: String::new(),
        engine: EngineKind::ClaudeCode.id().into(),
        answered_by: None,
        reason: None,
        access: None,
        managed_profile: None,
        network: None,
        folder: None,
        agreed_words: None,
        can_stop: false,
        cut: None,
    }
}

pub async fn publish(state: &AppState, thread_id: i64) {
    if let Ok(agents) = list(state, thread_id).await {
        state.bus.send(StreamMsg::Subagents { thread_id, agents });
    }
}

pub async fn transcript(state: &AppState, id: &str) -> ServiceResult<Vec<Step>> {
    let (thread_id, run) = run_view::parse_id(id).ok_or(ServiceError::NotFound)?;
    if let Some(run) = run {
        return run_view::steps(&state.pool, thread_id, run).await;
    }
    let (_, agent) = id.split_once('-').ok_or(ServiceError::NotFound)?;
    let (cwd, background) = thread_cwd(state, thread_id).await?;
    if !background {
        return Err(ServiceError::NotFound);
    }
    for session in workers_q::sessions_for_thread(&state.pool, thread_id).await? {
        let steps = match known_dir(state, &session).await {
            Some(dir) => sa::transcript_in(&dir, agent),
            None => sa::transcript(&state.config.claude_projects_dir, &cwd, &session, agent),
        };
        if let Some(steps) = steps {
            return Ok(steps);
        }
    }
    Err(ServiceError::NotFound)
}

pub fn spawn_watcher(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last: HashMap<i64, Vec<SubAgentView>> = HashMap::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            watch_once(&state, &mut last).await;
        }
    })
}

/// The conversations with a worker, with a run at work, or last told of one that may have ended since.
async fn watched(state: &AppState, last: &HashMap<i64, Vec<SubAgentView>>) -> BTreeSet<i64> {
    let mut threads: BTreeSet<i64> = state.workers.all().iter().map(|w| w.thread_id).collect();
    match runs_q::live(&state.pool).await {
        Ok(runs) => threads.extend(runs.iter().map(|r| r.thread_id)),
        Err(e) => tracing::warn!(error = %e, "the sub-agents at work were not listed"),
    }
    threads.extend(last.iter().filter(|(_, agents)| agents.iter().any(|a| a.can_stop)).map(|(thread_id, _)| *thread_id));
    threads
}

async fn watch_once(state: &AppState, last: &mut HashMap<i64, Vec<SubAgentView>>) {
    for thread_id in watched(state, last).await {
        let Ok(agents) = list(state, thread_id).await else { continue };
        if state.workers.get(thread_id).is_some()
            && agents.iter().any(|a| a.cut.is_some())
            && let Err(e) = crate::services::cut_answer::after_subagent_cut(state, thread_id).await
        {
            tracing::warn!(error = %e, thread_id, "a stopped sub-agent was not looked at");
        }
        if last.get(&thread_id) != Some(&agents) {
            last.insert(thread_id, agents.clone());
            state.bus.send(StreamMsg::Subagents { thread_id, agents });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::WorkerHandle;
    use crate::engine::claude_code::transcript::Parser;
    use crate::services::workers::{Running, WorkerEvent};

    fn agent(state: &str) -> SubAgentView {
        SubAgentView { id: "1-a".into(), thread_id: 1, agent_type: "general-purpose".into(), kind: "agent".into(), desc: "Fix A".into(), prompt: String::new(), model: "sonnet".into(), effort: String::new(), parent: None, depth: 1, state: state.into(), started: 0, ended: None, active_ms: 0, active_until: None, last_active: 0, turns: 0, tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: true, now: String::new(), engine: String::new(), answered_by: None, reason: None, access: None, managed_profile: None, network: None, folder: None, agreed_words: None, can_stop: false, cut: None }
    }

    #[test]
    fn a_shell_claude_code_reports_failed_is_failed_and_a_stopped_one_is_stopped() {
        // Recorded from Claude Code 2.1.358: one command exits 7, the other is stopped with TaskStop.
        let r = Running::new(1, 1, "claude-code", WorkerHandle { name: "nier-1".into() }, 100, false);
        let mut parser = Parser::new();
        for line in include_str!("../../../tests/fixtures/background-ends/session.jsonl").lines() {
            for event in parser.parse_line(line) {
                r.apply(WorkerEvent::Engine { kind: &event.kind, ts: event.ts }, 200);
            }
        }
        let shells: Vec<_> = r.read(|s| s.bg_shells.clone()).into_iter().map(|b| shell_view(1, b)).map(|v| (v.desc, v.state)).collect();
        assert_eq!(shells, [("sleep 2; exit 7".into(), "failed".into()), ("sleep 300".into(), "stopped".into())]);
    }

    #[test]
    fn a_running_agent_of_a_session_that_is_no_longer_live_is_failed() {
        assert_eq!(orphaned(agent("running"), true).state, "failed");
        assert_eq!(orphaned(agent("running"), false).state, "running");
        assert_eq!(orphaned(agent("done"), true).state, "done");
    }
}
