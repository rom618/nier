use crate::db::agent_runs::{self as q, RunRow, RunSums};
use crate::db::{DbError, Pool};
use crate::engine::claude_code::subagents::{Step, steps_of};
use crate::engine::{EngineEvent, EngineEventKind, EngineKind, profile_of};
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::subagent::SubAgentView;
use crate::util::text::{clip_chars, first_line};

/// The conversation of `"{thread}-{agent}"`, and the run's number when the agent is one Nier started.
pub fn parse_id(id: &str) -> Option<(i64, Option<i64>)> {
    let (thread, agent) = id.split_once('-')?;
    Some((thread.parse().ok()?, agent.strip_prefix("run").and_then(|n| n.parse().ok())))
}

/// Whether a run has the network: Codex's own word for its runs, what Nier set for the others.
pub(crate) fn network_of(row: &RunRow) -> Option<bool> {
    match EngineKind::parse(&row.engine) {
        Some(EngineKind::Codex) => row.applied_network,
        _ => Some(row.network),
    }
}

/// The model that answered, when it is not the one asked; an engine whose ids carry their provider reports a model without it.
pub(crate) fn answered_by(row: &RunRow) -> Option<&str> {
    let prefixed = profile_of(&row.engine).is_some_and(|p| p.provider_prefixed_models);
    let bare = row.model.split_once('/').filter(|_| prefixed).map(|(_, model)| model);
    row.reported_model.as_deref().filter(|m| *m != row.model && Some(*m) != bare)
}

/// The turns of a run so far; the pause before a message takes it back to work is not counted.
#[derive(Default)]
struct Clock {
    first: Option<i64>,
    last: Option<i64>,
    active_ms: i64,
    turns: i64,
    closed: bool,
}

impl Clock {
    fn read(mut self, event: &EngineEvent) -> Self {
        let works = matches!(event.kind, EngineEventKind::UserText { .. } | EngineEventKind::AssistantText { .. } | EngineEventKind::ToolCall { .. });
        let Some(ts) = event.ts.filter(|_| works || !self.closed) else { return self };
        if let Some(last) = self.last.filter(|_| !self.closed) {
            self.active_ms += (ts - last).max(0);
        }
        self.turns += i64::from(matches!(event.kind, EngineEventKind::UserText { .. }));
        self.closed = event.kind == EngineEventKind::TurnEnd;
        self.first.get_or_insert(ts);
        // Codex gives turn ends in whole seconds, which can fall before what was just said.
        self.last = self.last.max(Some(ts));
        self
    }
}

fn last_step(events: &[EngineEvent]) -> String {
    let said = events.iter().rev().find_map(|e| steps_of([e.kind.clone()]).pop());
    let line = said.map(|step| step.m.unwrap_or_else(|| format!("{} {}", step.tool.unwrap_or_default(), step.arg.unwrap_or_default())));
    clip_chars(first_line(&line.unwrap_or_default()), 120)
}

/// A sub-agent Nier started, as the conversation's list shows it.
pub fn view(row: &RunRow, sums: &[RunSums], events: &[EngineEvent]) -> SubAgentView {
    let live = matches!(row.state.as_str(), "queued" | "running");
    let clock = events.iter().fold(Clock::default(), Clock::read);
    let started = clock.first.or(row.started).unwrap_or(row.created);
    let total = |of: fn(&RunSums) -> i64| sums.iter().filter(|s| s.run_id == row.id).map(of).sum();
    let tokens = events.iter().rev().find_map(|e| match e.kind {
        EngineEventKind::Usage { input, cache_write, cache_read, .. } => Some(input + cache_write + cache_read),
        _ => None,
    });
    let reason = match row.state.as_str() {
        "queued" => row.wait_text.clone(),
        "failed" => row.fail_text.clone(),
        _ => None,
    };
    SubAgentView {
        id: format!("{}-run{}", row.thread_id, row.id),
        thread_id: row.thread_id,
        agent_type: "sub-agent".into(),
        kind: "agent".into(),
        desc: row.title.clone(),
        prompt: clip_chars(&row.prompt, 2000),
        model: row.model.clone(),
        effort: row.effort.clone().unwrap_or_default(),
        parent: row.parent_run.map(|parent| format!("{}-run{parent}", row.thread_id)),
        depth: row.depth,
        state: row.state.clone(),
        started,
        ended: row.ended.filter(|_| !live),
        active_ms: clock.active_ms,
        active_until: (row.state == "running" && !clock.closed).then(|| clock.last.unwrap_or(started)),
        last_active: clock.last.unwrap_or(0),
        turns: clock.turns,
        tokens: tokens.unwrap_or(0),
        input_tokens: total(|s| s.input),
        output_tokens: total(|s| s.output),
        cache_read_tokens: total(|s| s.cache_read),
        cache_write_tokens: total(|s| s.cache_write),
        background: true,
        now: last_step(events),
        engine: row.engine.clone(),
        answered_by: answered_by(row).map(String::from),
        reason,
        access: Some(row.access.clone()),
        managed_profile: row.managed_profile.clone(),
        network: network_of(row),
        folder: Some(row.cwd.clone()),
        agreed_words: row.agreed_words.clone(),
        can_stop: live,
        cut: None,
    }
}

pub async fn of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<SubAgentView>, DbError> {
    let rows = q::of_thread(pool, thread_id).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let sums = q::sums(pool, thread_id).await?;
    let mut views = Vec::new();
    for row in &rows {
        views.push(view(row, &sums, &q::outline(pool, row.id).await?));
    }
    Ok(views)
}

/// What a run said and did; another conversation's run is not found.
pub async fn steps(pool: &Pool, thread_id: i64, run: i64) -> ServiceResult<Vec<Step>> {
    q::get(pool, run).await?.filter(|r| r.thread_id == thread_id).ok_or(ServiceError::NotFound)?;
    Ok(steps_of(q::events(pool, run).await?.into_iter().map(|e| e.kind)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(state: &str) -> RunRow {
        let live = state == "queued" || state == "running";
        RunRow { id: 3, thread_id: 7, parent_run: None, depth: 1, engine: EngineKind::Codex.id().into(), model: "gpt-example".into(), effort: Some("high".into()), reported_model: None, title: "look".into(), prompt: "look around".into(), cwd: "/work".into(), access: "work".into(), network: false, agreed_words: Some("use codex".into()), state: state.into(), fail_kind: Some("quota".into()), fail_text: Some("no quota left".into()), wait_text: Some("waiting for memory".into()), session_id: None, created: 500, started: (state != "queued").then_some(1000), ended: (!live).then_some(9000), given_at: None, managed_profile: None, applied_network: None }
    }

    fn said(ts: i64, kind: EngineEventKind) -> EngineEvent {
        EngineEvent { uuid: None, ts: Some(ts), kind }
    }

    fn asked(ts: i64) -> EngineEvent {
        said(ts, EngineEventKind::UserText { text: "go".into() })
    }

    fn read_a_file(ts: i64) -> EngineEvent {
        said(ts, EngineEventKind::ToolCall { id: "t1".into(), name: "Read".into(), input: json!({"file_path": "a.rs"}) })
    }

    fn usage(ts: i64, input: i64) -> EngineEvent {
        said(ts, EngineEventKind::Usage { model: "gpt-example".into(), input, cache_write: 2, cache_read: 30, output: 4, message_id: format!("m{ts}") })
    }

    #[test]
    fn each_state_says_why_and_whether_it_can_be_stopped() {
        let cases = [("queued", Some("waiting for memory"), true, None), ("running", None, true, None), ("done", None, false, Some(9000)), ("failed", Some("no quota left"), false, Some(9000)), ("stopped", None, false, Some(9000))];
        for (state, reason, can_stop, ended) in cases {
            let v = view(&run(state), &[], &[]);
            assert_eq!((v.id.as_str(), v.thread_id, v.state.as_str()), ("7-run3", 7, state));
            assert_eq!((v.reason.as_deref(), v.can_stop, v.ended), (reason, can_stop, ended), "{state}");
            assert_eq!((v.kind.as_str(), v.desc.as_str(), v.prompt.as_str(), v.effort.as_str(), v.background, v.depth), ("agent", "look", "look around", "high", true, 1));
            assert_eq!((v.access.as_deref(), v.folder.as_deref(), v.agreed_words.as_deref(), v.parent), (Some("work"), Some("/work"), Some("use codex"), None));
        }
        assert_eq!(view(&run("queued"), &[], &[]).started, 500);
    }

    #[test]
    fn it_names_the_engine_and_the_model_that_ran_whatever_the_title_says() {
        let mut row = run("done");
        (row.title, row.prompt) = ("ask opus".into(), "you are gpt-9".into());
        assert_eq!(view(&row, &[], &[]).answered_by, None);
        row.reported_model = Some("fake".into());
        let v = view(&row, &[], &[]);
        assert_eq!((v.engine.as_str(), v.model.as_str(), v.answered_by.as_deref()), (EngineKind::Codex.id(), "gpt-example", Some("fake")));
    }

    #[test]
    fn a_model_reported_without_its_provider_is_the_one_asked_only_where_ids_carry_one() {
        let said = |engine: EngineKind, asked: &str, reported: &str| {
            let row = RunRow { engine: engine.id().into(), model: asked.into(), reported_model: Some(reported.into()), ..run("done") };
            answered_by(&row).map(String::from)
        };
        assert_eq!(said(EngineKind::Pi, "prov/model-a", "model-a"), None);
        assert_eq!(said(EngineKind::Pi, "prov/model-a", "prov/model-a"), None);
        assert_eq!(said(EngineKind::Pi, "prov/vendor/model-a", "vendor/model-a"), None);
        assert_eq!(said(EngineKind::Pi, "prov/model-a", "model-b").as_deref(), Some("model-b"));
        assert_eq!(said(EngineKind::Codex, "prov/model-a", "model-a").as_deref(), Some("model-a"));
    }

    #[test]
    fn time_counts_the_turns_and_not_the_pause_between_them() {
        let done = || said(6000, EngineEventKind::TurnEnd);
        let events = [asked(2000), done(), asked(20_000), read_a_file(21_000)];
        let v = view(&run("running"), &[], &events);
        assert_eq!((v.started, v.active_ms, v.active_until, v.last_active, v.turns, v.now.as_str()), (2000, 5000, Some(21_000), 21_000, 2, "Read a.rs"));
        let events = [asked(2000), done(), asked(20_000), said(22_000, EngineEventKind::TurnEnd)];
        let v = view(&run("done"), &[], &events);
        assert_eq!((v.active_ms, v.active_until), (6000, None));
        let v = view(&run("running"), &[], &[]);
        assert_eq!((v.started, v.active_ms, v.active_until, v.turns), (1000, 0, Some(1000), 0));
    }

    #[test]
    fn a_turn_ended_in_an_earlier_whole_second_takes_no_time_away() {
        let answered = said(1900, EngineEventKind::AssistantText { text: "\n\nfound it".into(), message_id: None, stop_reason: None });
        let v = view(&run("done"), &[], &[asked(1000), answered, said(1000, EngineEventKind::TurnEnd)]);
        assert_eq!((v.active_ms, v.last_active, v.now.as_str()), (900, 1900, "found it"));
    }

    #[test]
    fn tokens_are_those_of_the_runs_own_calls() {
        let sum = |run_id, model: &str, input| RunSums { run_id, engine: EngineKind::Codex.id().into(), model: model.into(), input, cache_write: 1, cache_read: 2, output: 3 };
        let v = view(&run("done"), &[sum(3, "a", 10), sum(3, "b", 20), sum(4, "a", 999)], &[usage(1, 100), usage(2, 200)]);
        assert_eq!((v.input_tokens, v.cache_write_tokens, v.cache_read_tokens, v.output_tokens, v.tokens), (30, 2, 4, 6, 232));
    }
}
