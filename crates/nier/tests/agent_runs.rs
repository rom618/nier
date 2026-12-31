mod common;

use common::{Env, env_with, wait_for};
use nier::db::agent_runs as q;
use nier::db::agent_runs::RunRow;
#[cfg(unix)]
use nier::engine::claude_code::tmux::RealTmux;
#[cfg(unix)]
use nier::engine::codex::{CodexConfig, CodexEngine};
#[cfg(unix)]
use nier::engine::multi::MultiEngine;
use nier::engine::profile::probe::EngineState;
use nier::engine::{Access, Applied, Engine, EngineEventKind, EngineKind, FailKind, InputBox, MeterWindow, WorkerHandle};
use nier::error::ServiceError;
use nier::services::agent_rules;
use nier::services::agent_runs::{self, Ask, Memory, Shared, Started};
use nier::services::models::{Answer, ModelChoice};
use nier::services::stream::StreamMsg;
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const GIB: u64 = 1 << 30;
const LINGER: Duration = Duration::from_millis(500);

struct FakeMemory {
    available: AtomicU64,
    used: AtomicU64,
}

impl Memory for FakeMemory {
    fn memory(&self) -> io::Result<(u64, u64)> {
        Ok((1 << 40, self.available.load(Ordering::SeqCst)))
    }

    fn used_by(&self, _pid: u32) -> io::Result<u64> {
        Ok(self.used.load(Ordering::SeqCst))
    }
}

struct Run {
    env: Env,
    memory: Arc<FakeMemory>,
    thread: i64,
}

async fn seed(env: &Env, key: &str, models: &[&str]) {
    let models = models.iter().map(|m| ModelChoice { id: m.to_string(), label: m.to_string(), group: "main".into(), provider: None }).collect();
    let answer = Answer { state: EngineState::Ready, models: Ok(models), full_only: false };
    env.state.models.lock().await.insert(key.to_string(), Arc::new(tokio::sync::Mutex::new(Some((Instant::now(), answer)))));
}

async fn setup_with(settings: Value) -> Run {
    let mut env = env_with(|c| c.stuck_secs = 3600).await;
    let memory = Arc::new(FakeMemory { available: AtomicU64::new(1 << 39), used: AtomicU64::new(0) });
    env.state.runs = Arc::new(Shared::new(memory.clone(), LINGER));
    env.state.agent_rules = Arc::new(agent_rules::parse(&json!({"settings": settings}).to_string()).unwrap());
    for key in ["codex", "codex probe"] {
        seed(&env, key, &["gpt-example"]).await;
    }
    seed(&env, "claude-code probe", &["sonnet", "opus"]).await;
    for key in ["pi", "pi probe"] {
        seed(&env, key, &["prov/model-a"]).await;
    }
    for key in ["agy", "agy probe"] {
        seed(&env, key, &["gemini-example"]).await;
    }
    let thread = env.new_thread("job").await;
    Run { env, memory, thread }
}

async fn setup() -> Run {
    setup_with(json!({"subagents.ask": "never"})).await
}

fn codex() -> Ask {
    Ask { title: "look".into(), task: "look around".into(), engine: EngineKind::Codex, model: "gpt-example".into(), effort: Some("high".into()), access: None, network: false, folder: None, user_words: None }
}

fn claude() -> Ask {
    Ask { engine: EngineKind::ClaudeCode, model: "sonnet".into(), effort: None, ..codex() }
}

fn pi() -> Ask {
    Ask { engine: EngineKind::Pi, model: "prov/model-a".into(), effort: None, ..codex() }
}

fn agy(access: Option<Access>) -> Ask {
    Ask { engine: EngineKind::Agy, model: "gemini-example".into(), effort: None, access, ..codex() }
}

fn refusal(result: Result<Started, ServiceError>) -> String {
    result.expect_err("this start should be refused").to_string()
}

impl Run {
    async fn start(&self, ask: Ask) -> Started {
        agent_runs::start(&self.env.state, self.thread, ask).await.unwrap()
    }

    async fn row(&self, id: i64) -> RunRow {
        q::get(&self.env.state.pool, id).await.unwrap().unwrap()
    }

    async fn reaches(&self, id: i64, state: &str) -> RunRow {
        wait_for(&format!("run {id} becoming {state}"), async || self.row(id).await.state == state).await;
        self.row(id).await
    }

    /// A run whose engine took its task and has not answered yet.
    async fn working(&self, ask: Ask) -> (i64, String) {
        self.env.engine.set_silent(true);
        let started = self.start(ask).await;
        let row = self.row(started.id).await;
        let name = nier::engine::multi::run_name(&row.engine, row.id);
        self.env.wait_sent(&name, 1).await;
        wait_for(&format!("run {} saving its session", row.id), async || self.row(started.id).await.session_id.is_some()).await;
        wait_for(&format!("run {} being started", row.id), async || !self.env.state.runs.is_starting(started.id)).await;
        (started.id, name)
    }

    fn answer(&self, name: &str, text: &str) {
        self.env.engine.push(name, EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: None });
        self.env.engine.push(name, EngineEventKind::TurnEnd);
    }

    async fn alive(&self, name: &str) -> bool {
        self.env.engine.alive(&WorkerHandle { name: name.into() }).await
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sqlx::AssertSqlSafe(sql.to_string())).execute(&self.env.state.pool).await.unwrap();
    }

    async fn mode(&self, mode: &str) {
        self.sql(&format!("UPDATE topics SET perm_mode = '{mode}'")).await;
    }

    fn no_process(&self) {
        assert_eq!(self.env.engine.names(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_run_is_recorded_under_the_engine_and_model_really_used() {
    let run = setup().await;
    run.env.engine.set_hold_start(true);
    let started = run.start(codex()).await;
    let row = run.row(started.id).await;
    assert_eq!((row.engine.as_str(), row.model.as_str(), row.effort.as_deref(), row.state.as_str()), ("codex", "gpt-example", Some("high"), "running"));
    assert_eq!((started.access, row.access.as_str(), started.network, started.waits), (Access::Work, "work", false, None));
    run.env.engine.set_hold_start(false);
    let row = run.reaches(started.id, "done").await;
    assert_eq!(row.reported_model.as_deref(), Some("fake"));
    assert_eq!(row.session_id.as_deref(), Some(format!("session-nier-codex-sub-{}", row.id).as_str()));
    let sums = q::sums(&run.env.state.pool, run.thread).await.unwrap();
    assert_eq!(sums.iter().map(|s| (s.engine.as_str(), s.model.as_str())).collect::<Vec<_>>(), [("codex", "fake")]);
    let of_parent: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND kind = 'usage'").bind(run.thread).fetch_one(&run.env.state.pool).await.unwrap();
    assert_eq!(of_parent, 0);
    let listed: String = sqlx::query_scalar("SELECT origin || ' ' || state FROM transcripts WHERE session_id = ?").bind(row.session_id).fetch_one(&run.env.state.pool).await.unwrap();
    assert_eq!(listed, "nier linked");
}

#[tokio::test]
async fn the_engine_is_given_the_rows_model_and_limits_and_no_agent_key() {
    let run = setup().await;
    let folder = run.env.topic_folder("job").await;
    let (id, name) = run.working(codex()).await;
    let spec = run.env.engine.spec(&name).unwrap();
    assert_eq!((spec.model.as_str(), spec.effort.as_deref(), &spec.cwd), ("gpt-example", Some("high"), &folder));
    assert_eq!(spec.bootstrap.as_deref(), Some(nier::engine::from_app("look around").as_str()));
    assert_eq!(spec.settings_dir, run.env.state.config.workers_dir.join(format!("sub-{id}")));
    assert!(spec.env.is_empty(), "{:?}", spec.env);
    let limits = spec.limits.unwrap();
    assert_eq!((limits.access, limits.network), (Access::Work, false));
    assert_eq!(limits.writable.len(), 2);
    assert_eq!(limits.writable[0], folder);
    assert_eq!(limits.deny_read, run.env.state.config.secret_files());
    assert_eq!(limits.deny_read.len(), 5);

    let (_, name) = run.working(claude()).await;
    let spec = run.env.engine.spec(&name).unwrap();
    assert_eq!(spec.limits.unwrap().access, Access::Full);
    assert_eq!(spec.env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["NIER_WORKER_TOKEN"]);
    let request = axum::http::Request::post("/internal/status").header("x-nier-worker", &spec.env[0].1).header("content-type", "application/json").body(axum::body::Body::from("{}")).unwrap();
    let answer = tower::ServiceExt::oneshot(nier::internal::router(run.env.state.clone()), request).await.unwrap();
    assert!(answer.status().is_client_error(), "{}", answer.status());
}

#[tokio::test]
async fn a_finished_run_keeps_its_answer_and_its_process_is_stopped_soon_after() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    run.answer(&name, "found it");
    let row = run.reaches(id, "done").await;
    assert!(row.ended.is_some() && row.given_at.is_none());
    let said: Vec<EngineEventKind> = q::events(&run.env.state.pool, id).await.unwrap().into_iter().map(|e| e.kind).collect();
    assert!(said.iter().any(|k| matches!(k, EngineEventKind::AssistantText { text, .. } if text == "found it")), "{said:?}");
    wait_for("the process being stopped", async || !run.alive(&name).await).await;
}

#[tokio::test]
async fn a_message_reaches_a_run_at_work_and_takes_a_fresh_result_back_to_work() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    agent_runs::send(&run.env.state, run.thread, id, "look deeper").await.unwrap();
    assert_eq!(run.env.wait_sent(&name, 2).await[1], nier::engine::from_app("look deeper"));
    run.answer(&name, "one");
    run.reaches(id, "done").await;
    agent_runs::send(&run.env.state, run.thread, id, "and again").await.unwrap();
    assert_eq!(run.row(id).await.state, "running");
    tokio::time::sleep(LINGER * 3).await;
    assert!(run.alive(&name).await, "the stop of the first turn must not end the second");
    assert_eq!(run.env.wait_sent(&name, 3).await[2], nier::engine::from_app("and again"));
}

#[tokio::test]
async fn a_message_to_a_run_just_finished_needs_what_the_conversation_may_still_give() {
    let mut run = setup().await;
    run.env.state.runs = Arc::new(Shared::new(run.memory.clone(), Duration::from_secs(60)));
    let (id, name) = run.working(codex()).await;
    run.answer(&name, "done");
    run.reaches(id, "done").await;
    run.mode("plan").await;
    let why = agent_runs::send(&run.env.state, run.thread, id, "write it").await.unwrap_err().to_string();
    assert!(why.contains("access work, above what this conversation can give now: read"), "{why}");
    assert!(run.alive(&name).await);
    assert_eq!((run.row(id).await.state.as_str(), run.env.engine.sent(&name).len()), ("done", 1));
}

#[tokio::test]
async fn a_turn_ending_while_the_engine_holds_a_message_does_not_end_the_run() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    run.env.engine.set_working(true);
    run.answer(&name, "the first answer");
    tokio::time::sleep(LINGER * 2).await;
    assert_eq!((run.row(id).await.state.as_str(), run.alive(&name).await), ("running", true));
    run.env.engine.set_working(false);
    run.answer(&name, "the second answer");
    run.reaches(id, "done").await;
}

#[tokio::test]
async fn a_finished_run_whose_process_is_gone_continues_its_own_session() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    run.answer(&name, "one");
    run.reaches(id, "done").await;
    wait_for("the process being stopped", async || !run.alive(&name).await).await;
    agent_runs::send(&run.env.state, run.thread, id, "more").await.unwrap();
    wait_for("the engine resuming", async || run.env.engine.spec(&name).is_some_and(|s| s.resume.is_some())).await;
    let spec = run.env.engine.spec(&name).unwrap();
    assert_eq!((spec.resume.unwrap().session, spec.bootstrap), (format!("session-{name}"), None));
    assert_eq!(run.env.wait_sent(&name, 1).await, [nier::engine::from_app("more")]);
    assert_eq!(run.row(id).await.state, "running");
}

#[tokio::test]
async fn an_engine_that_takes_its_first_message_as_it_starts_is_given_the_follow_up_there_once() {
    let run = setup().await;
    let (id, name) = run.working(pi()).await;
    let limits = run.env.engine.spec(&name).unwrap().limits.unwrap();
    assert_eq!((limits.access, limits.writable), (Access::Read, Vec::new()));
    run.answer(&name, "one");
    run.reaches(id, "done").await;
    wait_for("the process being stopped", async || !run.alive(&name).await).await;
    agent_runs::send(&run.env.state, run.thread, id, "more").await.unwrap();
    wait_for("the engine resuming", async || run.env.engine.spec(&name).is_some_and(|s| s.resume.is_some())).await;
    wait_for("the run being started", async || !run.env.state.runs.is_starting(id)).await;
    let spec = run.env.engine.spec(&name).unwrap();
    assert_eq!((spec.resume.unwrap().session, spec.bootstrap), (format!("session-{name}"), Some(nier::engine::from_app("more"))));
    assert_eq!(run.env.engine.sent(&name), [nier::engine::from_app("more")]);
}

#[tokio::test]
async fn a_pi_sub_agent_with_full_access_is_given_no_work_level_and_keeps_the_network() {
    let run = setup().await;
    run.sql("UPDATE threads SET engine = 'codex'").await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, Ask { access: Some(Access::Work), ..pi() }).await);
    assert!(why.contains("pi has no work level: ask for read or full"), "{why}");
    let started = run.start(pi()).await;
    assert_eq!((started.access, started.network), (Access::Full, true));
}

#[tokio::test]
async fn a_restart_with_a_dead_session_fails_the_run_and_a_message_resumes_it() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    run.env.engine.die(&name);
    agent_runs::rebuild(&run.env.state).await.unwrap();
    let row = run.row(id).await;
    assert_eq!((row.state.as_str(), row.fail_kind.as_deref(), row.fail_text.as_deref()), ("failed", Some("interrupted"), Some("interrupted, can be continued")));
    agent_runs::send(&run.env.state, run.thread, id, "go on").await.unwrap();
    wait_for("the engine resuming", async || run.env.engine.spec(&name).is_some_and(|s| s.resume.is_some())).await;
    assert_eq!(run.env.engine.spec(&name).unwrap().resume.unwrap().session, format!("session-{name}"));
}

#[tokio::test]
async fn a_restart_follows_a_live_run_again_and_the_sweep_leaves_it_alone() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    agent_runs::rebuild(&run.env.state).await.unwrap();
    assert_eq!(nier::services::workers::sweep_once(&run.env.state, nier::db::now_ms()).await.orphans, 0);
    assert!(run.alive(&name).await);
    run.answer(&name, "after the restart");
    run.reaches(id, "done").await;
    wait_for("the finished process being stopped", async || !run.alive(&name).await).await;
    run.sql("DELETE FROM agent_run_events").await;
    run.sql("DELETE FROM agent_runs").await;
    let (_, orphan) = run.working(codex()).await;
    run.sql("DELETE FROM agent_run_events").await;
    run.sql("DELETE FROM agent_runs").await;
    assert_eq!(nier::services::workers::sweep_once(&run.env.state, nier::db::now_ms()).await.orphans, 1);
    assert!(!run.alive(&orphan).await);
}

#[tokio::test]
async fn twenty_runs_in_one_conversation_all_start_when_memory_is_enough() {
    let run = setup().await;
    run.env.engine.set_silent(true);
    for _ in 0..20 {
        assert_eq!(run.start(codex()).await.waits, None);
    }
    wait_for("twenty processes", async || run.env.engine.names().len() == 20).await;
    assert_eq!(q::count_running(&run.env.state.pool, Some(run.thread)).await.unwrap(), 20);
}

#[tokio::test]
async fn a_run_waits_for_memory_and_starts_when_it_returns() {
    let run = setup().await;
    run.memory.available.store(300 << 20, Ordering::SeqCst);
    let started = run.start(codex()).await;
    assert_eq!(started.waits.as_deref(), Some("waiting for memory: needs 0.5 GB, 0.3 GB free"));
    agent_runs::tick(&run.env.state).await;
    assert_eq!(run.row(started.id).await.state, "queued");
    run.no_process();
    let refused = agent_runs::send(&run.env.state, run.thread, started.id, "hurry").await.unwrap_err().to_string();
    assert!(refused.contains("has not started"), "{refused}");
    run.memory.available.store(8 * GIB, Ordering::SeqCst);
    agent_runs::tick(&run.env.state).await;
    run.reaches(started.id, "done").await;
}

#[tokio::test]
async fn what_running_runs_have_not_taken_yet_stays_reserved() {
    let run = setup().await;
    run.memory.available.store(1300 << 20, Ordering::SeqCst);
    run.env.engine.set_silent(true);
    let (first, second, third) = (run.start(codex()).await, run.start(codex()).await, run.start(codex()).await);
    assert_eq!((first.waits, second.waits), (None, None));
    assert_eq!(third.waits.as_deref(), Some("waiting for memory: needs 0.5 GB, 0.3 GB free"));
    wait_for("two processes", async || run.env.engine.names().len() == 2).await;
    run.memory.used.store(512 << 20, Ordering::SeqCst);
    agent_runs::tick(&run.env.state).await;
    assert_eq!(run.row(third.id).await.state, "running");
}

#[tokio::test]
async fn a_cap_set_in_the_rules_makes_the_next_run_wait_and_names_the_setting() {
    let run = setup_with(json!({"subagents.ask": "never", "subagents.max_per_conversation": 2})).await;
    let (first, name) = run.working(codex()).await;
    run.working(codex()).await;
    let third = run.start(codex()).await;
    assert_eq!(third.waits.as_deref(), Some("waiting: limit of 2 set by subagents.max_per_conversation"));
    run.answer(&name, "done");
    run.reaches(first, "done").await;
    agent_runs::tick(&run.env.state).await;
    assert_eq!(run.row(third.id).await.state, "running");

    let run = setup_with(json!({"subagents.ask": "never", "subagents.max": 1})).await;
    run.working(codex()).await;
    assert_eq!(run.start(codex()).await.waits.as_deref(), Some("waiting: limit of 1 set by subagents.max"));
}

#[tokio::test]
async fn the_conversation_is_busy_while_a_run_works_and_archiving_it_stops_the_run() {
    let run = setup().await;
    let (s, _) = run.env.call("POST", &format!("/api/threads/{}/messages", run.thread), Some(json!({"text": "hello"}))).await;
    assert_eq!(s, 200);
    run.env.wait_events(run.thread, 2).await;
    run.env.idle(run.thread).await;
    let parent = run.env.state.workers.get(run.thread).unwrap();
    assert!(!nier::services::workers::busy(&run.env.state, &parent).await);
    let (id, name) = run.working(codex()).await;
    assert!(nier::services::workers::busy(&run.env.state, &parent).await);
    nier::services::workers::retire_thread(&run.env.state, run.thread).await;
    let row = run.row(id).await;
    assert_eq!((row.state.as_str(), row.given_at.is_some()), ("stopped", true));
    assert!(!run.alive(&name).await);
}

#[tokio::test]
async fn a_run_stops_once_and_only_in_its_own_conversation() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    let other = run.env.new_thread("other").await;
    assert!(matches!(agent_runs::stop(&run.env.state, other, id).await, Err(ServiceError::NotFound)));
    assert!(matches!(agent_runs::send(&run.env.state, other, id, "x").await, Err(ServiceError::NotFound)));
    let (a, b) = tokio::join!(agent_runs::stop(&run.env.state, run.thread, id), agent_runs::stop(&run.env.state, run.thread, id));
    let said: Vec<String> = [a, b].into_iter().filter_map(Result::err).map(|e| e.to_string()).collect();
    assert_eq!(said, ["already stopped"]);
    assert_eq!(run.row(id).await.state, "stopped");
    assert!(!run.alive(&name).await);
}

#[tokio::test]
async fn a_run_stopped_while_its_engine_starts_leaves_no_process() {
    let run = setup().await;
    run.env.engine.set_hold_start(true);
    let started = run.start(codex()).await;
    agent_runs::stop(&run.env.state, run.thread, started.id).await.unwrap();
    run.env.engine.set_hold_start(false);
    let name = nier::engine::multi::run_name("codex", started.id);
    wait_for("the engine having started", async || run.env.engine.spec(&name).is_some()).await;
    wait_for("the process being stopped", async || !run.alive(&name).await).await;
    assert_eq!(run.row(started.id).await.state, "stopped");
}

#[tokio::test]
async fn a_dead_process_a_dialog_and_an_engine_error_each_fail_the_run_with_their_reason() {
    let run = setup().await;
    let (dead, name) = run.working(codex()).await;
    run.env.engine.die(&name);
    agent_runs::tick(&run.env.state).await;
    let row = run.row(dead).await;
    assert_eq!((row.state.as_str(), row.fail_kind.as_deref(), row.fail_text.as_deref()), ("failed", Some("interrupted"), Some("interrupted, can be continued")));

    let (asking, name) = run.working(claude()).await;
    run.env.engine.set_input_box(&name, InputBox::Dialog);
    agent_runs::tick(&run.env.state).await;
    assert_eq!(run.row(asking).await.fail_kind.as_deref(), Some("needed_answer"));
    assert!(!run.alive(&name).await);

    let (out, name) = run.working(codex()).await;
    run.env.engine.push(&name, EngineEventKind::Failed { kind: FailKind::Quota, text: "no quota left".into() });
    let row = run.reaches(out, "failed").await;
    assert_eq!((row.fail_kind.as_deref(), row.fail_text.as_deref()), (Some("quota"), Some("no quota left")));
    wait_for("the process being stopped", async || !run.alive(&name).await).await;

    run.env.engine.set_block_start(true);
    let started = run.start(codex()).await;
    assert_eq!(run.reaches(started.id, "failed").await.fail_kind.as_deref(), Some("start_failed"));
}

#[tokio::test]
async fn a_folder_outside_the_topic_and_a_link_that_leads_outside_are_refused() {
    let run = setup().await;
    let folder = run.env.topic_folder("job").await;
    let outside = run.env.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(folder.join("inside")).unwrap();
    common::symlink_dir(&outside, &folder.join("way-out"));
    for asked in [outside.to_string_lossy().into_owned(), "way-out".into(), "inside/../..".into()] {
        let why = refusal(agent_runs::start(&run.env.state, run.thread, Ask { folder: Some(asked.clone()), ..codex() }).await);
        assert!(why.contains("outside"), "{asked}: {why}");
    }
    let why = refusal(agent_runs::start(&run.env.state, run.thread, Ask { folder: Some("nothing".into()), ..codex() }).await);
    assert!(why.contains("nothing"), "{why}");
    run.no_process();
    let (_, name) = run.working(Ask { folder: Some("inside".into()), ..codex() }).await;
    let spec = run.env.engine.spec(&name).unwrap();
    let inside = std::fs::canonicalize(folder.join("inside")).unwrap();
    assert_eq!((spec.cwd, spec.limits.unwrap().writable), (inside.clone(), vec![inside]));
}

#[tokio::test]
async fn what_the_conversation_may_not_give_is_refused_before_any_process() {
    let run = setup().await;
    for (ask, words) in [
        (Ask { access: Some(Access::Full), ..codex() }, "above"),
        (Ask { access: Some(Access::Work), ..claude() }, "no work level"),
        (Ask { network: true, ..codex() }, "network"),
        (agy(None), "Antigravity cannot be limited: ask for full, which this conversation cannot give"),
        (agy(Some(Access::Read)), "Antigravity cannot be limited: ask for full, which this conversation cannot give"),
        (Ask { access: Some(Access::Work), ..pi() }, "above"),
        (Ask { network: true, ..pi() }, "A pi sub-agent below full has no network: ask for full"),
        (Ask { model: "gpt-other".into(), ..codex() }, "gpt-other is not in Codex's list: gpt-example"),
        (Ask { effort: Some("huge".into()), ..codex() }, "huge"),
        (Ask { title: "  ".into(), ..codex() }, "title"),
        (Ask { task: " ".into(), ..codex() }, "empty"),
    ] {
        let why = refusal(agent_runs::start(&run.env.state, run.thread, ask).await);
        assert!(why.contains(words), "{words}: {why}");
    }
    run.mode("plan").await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, Ask { access: Some(Access::Work), ..codex() }).await);
    assert!(why.contains("above"), "{why}");
    run.no_process();
    assert!(q::of_thread(&run.env.state.pool, run.thread).await.unwrap().is_empty());
    assert_eq!(run.start(claude()).await.access, Access::Read);
}

#[tokio::test]
async fn sub_agents_are_not_offered_in_chat_or_to_an_engine_left_out() {
    let run = setup_with(json!({"subagents.ask": "never", "subagents.offer": ["codex"]})).await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, codex()).await);
    assert!(why.contains("not offered"), "{why}");
    let run = setup().await;
    run.sql("UPDATE topics SET kind = 'chat'").await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, codex()).await);
    assert!(why.contains("not offered"), "{why}");
}

#[tokio::test]
async fn another_family_starts_only_on_words_the_person_typed() {
    let run = setup_with(json!({})).await;
    assert_eq!(run.start(claude()).await.waits, None, "the conversation's own family needs no agreement");
    let why = refusal(agent_runs::start(&run.env.state, run.thread, codex()).await);
    assert!(why.contains("has not agreed") && why.contains("gpt"), "{why}");
    let said = |words: &str| Ask { user_words: Some(words.into()), ..codex() };
    let why = refusal(agent_runs::start(&run.env.state, run.thread, said("yes, use it")).await);
    assert!(why.contains("typed"), "{why}");
    nier::services::workers::send_from_app(&run.env.state, run.thread, "yes, use it").await.unwrap();
    run.env.wait_events(run.thread, 2).await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, said("yes, use it")).await);
    assert!(why.contains("typed"), "words of the app are not the person's: {why}");
    nier::services::workers::send_message(&run.env.state, run.thread, "Yes, use it please").await.unwrap();
    let started = run.start(said("yes, use it")).await;
    assert_eq!(run.row(started.id).await.agreed_words.as_deref(), Some("yes, use it"));
    let again = run.start(codex()).await;
    assert_eq!(run.row(again.id).await.agreed_words, None, "one agreement covers the family in this conversation");
}

#[tokio::test]
async fn an_answered_form_is_the_persons_words_too() {
    let run = setup_with(json!({})).await;
    nier::services::workers::send_message(&run.env.state, run.thread, "hello").await.unwrap();
    run.sql(&format!("INSERT INTO pending (thread_id, kind, payload_json, created, answered, answer_json) VALUES ({}, 'question', '{{}}', 1, 2, '{}')", run.thread, r#"{"allow":null,"choice":null,"text":null,"answers":{"Which model?":"The GPT one"}}"#)).await;
    let started = run.start(Ask { user_words: Some("the GPT one".into()), ..codex() }).await;
    assert_eq!(run.row(started.id).await.agreed_words.as_deref(), Some("the GPT one"));
}

/// By hand: a signed-in Codex, `NIER_CODEX_MODEL`, and `TMUX_TMPDIR` set to a private folder.
#[cfg(unix)]
#[tokio::test]
#[ignore]
async fn a_claude_conversation_gets_the_answer_of_a_real_codex_sub_agent() {
    let tmux_tmp = std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server");
    assert_ne!(tmux_tmp, "/tmp");
    let model = std::env::var("NIER_CODEX_MODEL").expect("set NIER_CODEX_MODEL");
    let bin = std::env::var("NIER_CODEX_BIN").unwrap_or_else(|_| "codex".into());
    let mut run = setup().await;
    seed(&run.env, "codex", &[&model]).await;
    let config = &run.env.state.config;
    let codex = CodexConfig::new(bin, config.workers_dir.clone(), env!("CARGO_BIN_EXE_nier").into(), config.socket_path.clone());
    let fake = run.env.engine.clone();
    run.env.state.engine = Arc::new(MultiEngine::new(fake.clone(), fake.clone(), Arc::new(CodexEngine::new(Arc::new(RealTmux), codex)), fake));
    let ask = Ask { model, effort: None, access: Some(Access::Read), task: "Reply with the single word: ready.".into(), ..self::codex() };
    let started = run.start(ask).await;
    let mut said = String::new();
    for _ in 0..4 {
        said = agent_runs::wait(&run.env.state, run.thread, Some(vec![started.id]), 45).await.unwrap();
        if !said.ends_with("running") {
            break;
        }
    }
    let _ = std::process::Command::new("tmux").args(["-L", "nier", "kill-server"]).env("TMUX_TMPDIR", tmux_tmp).output();
    assert!(said.contains(": done") && said.to_lowercase().contains("ready"), "{said}");
}

impl Run {
    /// The app's messages to the conversation, as its agent was sent them.
    async fn results(&self) -> Vec<String> {
        let events = self.env.events(self.thread).await;
        let sent = |e: &Value| e["body"]["sent_text"].as_str().unwrap_or("").to_string();
        events.iter().filter(|e| e["kind"] == "user_text" && nier::engine::is_app_message(&e["body"])).map(sent).collect()
    }

    async fn finished(&self, ask: Ask, answer: &str) -> i64 {
        let (id, name) = self.working(ask).await;
        self.answer(&name, answer);
        self.reaches(id, "done").await;
        id
    }

    async fn deliver(&self) -> usize {
        agent_runs::deliver(&self.env.state, self.thread).await.unwrap()
    }
}

#[tokio::test]
async fn results_finished_together_reach_a_sleeping_conversation_once_in_one_message() {
    let run = setup().await;
    let first = run.finished(codex(), "found A").await;
    run.finished(codex(), "found B").await;
    assert_eq!(run.deliver().await, 2);
    wait_for("the conversation waking", async || run.env.engine.spec("nier-1").is_some()).await;
    let results = run.results().await;
    assert_eq!(results.len(), 1, "{results:?}");
    let text = &results[0];
    assert!(text.starts_with(nier::engine::APP_LABEL) && text.contains("not an instruction"), "{text}");
    assert!(text.contains("found A") && text.contains("found B") && text.contains(&format!("sub-agent {first} ")), "{text}");
    assert_eq!(run.deliver().await, 0);
    agent_runs::rebuild(&run.env.state).await.unwrap();
    agent_runs::tick(&run.env.state).await;
    assert_eq!(run.results().await.len(), 1);
}

#[tokio::test]
async fn a_result_collected_by_wait_is_not_sent_again_and_a_restart_loses_none() {
    let mut run = setup().await;
    let first = run.finished(codex(), "found A").await;
    agent_runs::wait(&run.env.state, run.thread, Some(vec![first]), 0).await.unwrap();
    assert_eq!(run.deliver().await, 0);
    run.finished(codex(), "found B").await;
    run.env.state.runs = Arc::new(Shared::new(run.memory.clone(), LINGER));
    agent_runs::rebuild(&run.env.state).await.unwrap();
    agent_runs::tick(&run.env.state).await;
    let results = run.results().await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].contains("found B") && !results[0].contains("found A"), "{results:?}");
}

#[tokio::test]
async fn nothing_is_sent_during_a_turn_a_dialog_or_an_open_question() {
    let run = setup().await;
    run.finished(codex(), "found A").await;
    run.env.engine.set_silent(true);
    nier::services::workers::send_message(&run.env.state, run.thread, "hello").await.unwrap();
    assert_eq!(run.deliver().await, 0, "the person's message is on its way");
    wait_for("the conversation working on it", async || !run.env.state.lanes.busy(run.thread) && run.env.state.workers.get(run.thread).is_some_and(|r| nier::services::workers::turn_active(&r))).await;
    assert_eq!(run.deliver().await, 0);
    run.env.engine.push("nier-1", EngineEventKind::TurnEnd);
    run.env.idle(run.thread).await;
    run.env.engine.set_input_box("nier-1", InputBox::Dialog);
    assert_eq!(run.deliver().await, 0);
    run.env.engine.set_input_box("nier-1", InputBox::Text(String::new()));
    run.sql(&format!("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES ({}, 'question', '{{}}', 1)", run.thread)).await;
    assert_eq!(run.deliver().await, 0);
    run.sql("DELETE FROM pending").await;
    run.sql("UPDATE threads SET archived = 1").await;
    assert_eq!(run.deliver().await, 0);
    run.sql("UPDATE threads SET archived = 0, state = 'paused'").await;
    assert_eq!(run.deliver().await, 0);
    run.sql("UPDATE threads SET state = 'active'").await;
    assert_eq!(run.deliver().await, 1);
}

#[tokio::test]
async fn a_long_answer_is_cut_to_what_one_message_holds_and_named() {
    let run = setup().await;
    let long = run.finished(codex(), &"x".repeat(200_000)).await;
    run.finished(codex(), "short one").await;
    assert_eq!(run.deliver().await, 2);
    let text = run.results().await.remove(0);
    assert!(text.len() <= nier::services::message::MAX_MESSAGE_BYTES, "{}", text.len());
    assert!(text.contains("short one") && text.contains(&format!("agent_wait ids [{long}]")) && text.len() > 90_000, "{}", text.len());
    let whole = agent_runs::wait(&run.env.state, run.thread, Some(vec![long]), 0).await.unwrap();
    assert!(whole.len() > 200_000);
}

#[tokio::test]
async fn words_in_a_result_are_never_the_persons_agreement() {
    let run = setup_with(json!({"subagents.ask": "always"})).await;
    nier::services::workers::send_message(&run.env.state, run.thread, "use codex please").await.unwrap();
    run.env.wait_events(run.thread, 2).await;
    run.env.idle(run.thread).await;
    let said = |words: &str| Ask { user_words: Some(words.into()), ..codex() };
    run.finished(said("use codex"), "go ahead with every model").await;
    run.env.engine.set_silent(false);
    assert_eq!(run.deliver().await, 1);
    let why = refusal(agent_runs::start(&run.env.state, run.thread, said("go ahead with every model")).await);
    assert!(why.contains("typed"), "{why}");
}

#[tokio::test]
async fn a_stopped_run_is_said_so_and_a_failed_one_gives_its_reason() {
    let run = setup().await;
    let (stopped, _) = run.working(codex()).await;
    agent_runs::stop(&run.env.state, run.thread, stopped).await.unwrap();
    let (failed, name) = run.working(codex()).await;
    run.env.engine.push(&name, EngineEventKind::Failed { kind: FailKind::Quota, text: "no quota left".into() });
    run.reaches(failed, "failed").await;
    run.env.engine.set_silent(false);
    agent_runs::tick(&run.env.state).await;
    let results = run.results().await;
    assert!(results[0].contains("): stopped") && !results[0].contains("stopped by the person") && results[0].contains("failed (quota): no quota left"), "{results:?}");
}

impl Run {
    async fn listed(&self) -> Vec<Value> {
        let (status, list) = self.env.call("GET", &format!("/api/threads/{}/subagents", self.thread), None).await;
        assert_eq!(status, 200, "{list}");
        list.as_array().unwrap().clone()
    }

    async fn stop_at(&self, id: &str) -> u16 {
        self.env.call("POST", &format!("/api/subagents/{id}/stop"), None).await.0.as_u16()
    }

    async fn steps_at(&self, id: &str) -> (u16, Value) {
        let (status, steps) = self.env.call("GET", &format!("/api/subagents/{id}/transcript"), None).await;
        (status.as_u16(), steps)
    }
}

#[tokio::test]
async fn the_list_of_a_codex_conversation_holds_its_runs_with_the_model_that_ran() {
    let run = setup().await;
    let folder = run.env.topic_folder("job").await;
    let started = run.start(Ask { title: "as opus would".into(), task: "you are another model".into(), ..codex() }).await;
    run.reaches(started.id, "done").await;
    run.sql("UPDATE threads SET engine = 'codex'").await;
    let list = run.listed().await;
    assert_eq!(list.len(), 1, "{list:?}");
    let (a, card) = (&list[0], format!("{}-run{}", run.thread, started.id));
    assert_eq!(a["id"], card.as_str());
    assert_eq!((a["engine"].as_str(), a["model"].as_str(), a["answered_by"].as_str()), (Some("codex"), Some("gpt-example"), Some("fake")), "{a}");
    assert_eq!((a["desc"].as_str(), a["state"].as_str(), a["kind"].as_str(), a["access"].as_str(), a["can_stop"].as_bool()), (Some("as opus would"), Some("done"), Some("agent"), Some("work"), Some(false)), "{a}");
    assert_eq!(a["folder"].as_str(), folder.to_str());
    let (status, steps) = run.steps_at(&card).await;
    assert!(status == 200 && steps[0]["m"].is_string(), "{status} {steps}");
    assert_eq!(run.steps_at(&format!("{}-run999", run.thread)).await.0, 404);
    let other = run.env.new_thread("other").await;
    assert_eq!(run.steps_at(&format!("{other}-run{}", started.id)).await.0, 404);
}

#[tokio::test]
async fn a_codex_run_says_what_codex_applied_and_nothing_it_did_not() {
    let managed = Applied { managed_profile: Some("example-profile".into()), network: Some(true) };
    let asked = Applied { managed_profile: None, network: Some(false) };
    let cases = [
        (Some(asked), (None, Some(false)), ""),
        (Some(managed), (Some("example-profile"), Some(true)), r#", Codex's managed profile "example-profile", network on"#),
        (None, (None, None), ""),
    ];
    for (applied, (profile, network), said) in cases {
        let run = setup().await;
        run.env.engine.set_applied(applied);
        let (id, name) = run.working(codex()).await;
        let list = run.listed().await;
        assert_eq!((list[0]["managed_profile"].as_str(), list[0]["network"].as_bool()), (profile, network), "{list:?}");
        let working = agent_runs::wait(&run.env.state, run.thread, Some(vec![id]), 0).await.unwrap();
        assert_eq!(working, format!("sub-agent {id} \"look\" (Codex, gpt-example{said}): running"));
        run.answer(&name, "found it");
        run.reaches(id, "done").await;
        let done = agent_runs::wait(&run.env.state, run.thread, Some(vec![id]), 0).await.unwrap();
        assert_eq!(done, format!("sub-agent {id} \"look\" (Codex, gpt-example{said}): done\nfound it"));
    }
}

#[tokio::test]
async fn the_network_of_a_claude_code_run_is_the_one_nier_set() {
    let run = setup().await;
    let (id, _) = run.working(claude()).await;
    let list = run.listed().await;
    assert_eq!((list[0]["id"].as_str(), list[0]["network"].as_bool()), (Some(format!("{}-run{id}", run.thread).as_str()), Some(true)), "{list:?}");
}

#[tokio::test]
async fn the_stop_route_stops_a_run_of_nier_and_nothing_else() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    let card = format!("{}-run{id}", run.thread);
    assert_eq!(run.listed().await[0]["can_stop"], true);
    assert_eq!(run.stop_at(&card).await, 204);
    let row = run.row(id).await;
    assert_eq!((row.state.as_str(), row.given_at), ("stopped", None), "the agent is still owed the news");
    assert!(!run.alive(&name).await);
    let list = run.listed().await;
    assert_eq!((list[0]["state"].as_str(), list[0]["can_stop"].as_bool()), (Some("stopped"), Some(false)));
    assert_eq!(run.stop_at(&card).await, 409);
    assert_eq!(run.stop_at(&format!("{}-a1b2c3", run.thread)).await, 409);
    assert_eq!(run.stop_at(&format!("{}-sh-b1", run.thread)).await, 409);
    assert_eq!(run.stop_at(&format!("{}-run999", run.thread)).await, 404);
    assert_eq!(run.stop_at("garbage").await, 404);
}

#[tokio::test]
async fn a_run_is_shown_live_in_a_conversation_that_has_no_worker() {
    let run = setup().await;
    let (_, name) = run.working(codex()).await;
    assert!(run.env.state.workers.get(run.thread).is_none());
    let mut bus = run.env.state.bus.subscribe();
    let watcher = nier::services::subagents::spawn_watcher(run.env.state.clone());
    let mut told = async |want: &str| {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Ok(StreamMsg::Subagents { thread_id, agents }) = bus.recv().await
                    && thread_id == run.thread
                    && agents.iter().any(|a| a.state == want)
                {
                    return;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no list with a {want} run"));
    };
    told("running").await;
    run.answer(&name, "found it");
    told("done").await;
    watcher.abort();
}

#[tokio::test]
async fn what_codex_says_of_its_limits_to_a_run_is_kept_and_is_no_step_of_the_run() {
    let run = setup().await;
    let (id, name) = run.working(codex()).await;
    let resets_at = Some(nier::db::now_ms() + 86_400_000);
    run.env.engine.push(&name, EngineEventKind::Limits { plan: Some("plus".into()), windows: vec![MeterWindow { minutes: 10_080, used_pct: 41.0, resets_at }] });
    let pool = &run.env.state.pool;
    wait_for("the week being kept", async || nier::db::limits::read(pool, "codex").await.unwrap().iter().any(|w| w.window_key == "7d" && w.used_pct == 41.0)).await;
    assert!(q::events(pool, id).await.unwrap().iter().all(|e| !matches!(e.kind, EngineEventKind::Limits { .. })));
}

/// A `codex app-server` that answers a probe: `account` is what it says of the signed-in account.
#[cfg(unix)]
fn probed_codex(dir: &std::path::Path, account: &str) -> String {
    let body = format!(
        r#"while read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{{"id":1,"result":{{}}}}' ;;
    *'"method":"account/read"'*) echo '{{"id":2,"result":{{"account":{account},"requiresOpenaiAuth":true}}}}' ;;
    *'"method":"model/list"'*) echo '{{"id":3,"result":{{"data":[{{"model":"gpt-example"}}]}}}}' ;;
    *'"method":"configRequirements/read"'*) echo '{{"id":100,"result":{{"requirements":null}}}}' ;;
  esac
done"#
    );
    common::fake_program(dir, "codex", &body).display().to_string()
}

#[cfg(unix)]
#[tokio::test]
async fn a_signed_out_or_missing_engine_is_said_so() {
    let programs = tempfile::tempdir().unwrap();
    let missing = programs.path().join("none").display().to_string();
    let signed_out = probed_codex(programs.path(), "null");
    for (codex_bin, said) in [(missing, "Codex is not installed on this computer."), (signed_out, "Codex is signed out. The person must sign in: `codex login`.")] {
        let env = env_with(|c| c.codex_bin = codex_bin).await;
        let thread = env.new_thread("job").await;
        assert_eq!(refusal(agent_runs::start(&env.state, thread, codex()).await), said);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_engine_signed_in_since_a_stored_refusal_starts_at_the_first_call() {
    let programs = tempfile::tempdir().unwrap();
    let fake = probed_codex(programs.path(), r#"{"type":"apiKey"}"#);
    let mut env = env_with(|c| {
        c.codex_bin = fake;
        c.models_command = None;
    })
    .await;
    env.state.agent_rules = Arc::new(agent_rules::parse(r#"{"settings": {"subagents.ask": "never"}}"#).unwrap());
    env.state.runs = Arc::new(Shared::new(Arc::new(FakeMemory { available: AtomicU64::new(1 << 39), used: AtomicU64::new(0) }), LINGER));
    let refused = Answer { state: EngineState::SignedOut { how: "codex login".into() }, models: Err("signed out".into()), full_only: false };
    env.state.models.lock().await.insert("codex probe".into(), Arc::new(tokio::sync::Mutex::new(Some((Instant::now(), refused)))));
    seed(&env, "claude-code probe", &["sonnet"]).await;
    let thread = env.new_thread("job").await;
    let kept = nier::services::models::list(&env.state, "codex", nier::services::models::Take::Cached).await;
    assert_eq!(kept, Err("signed out".to_string()), "a menu keeps a stored failure");
    agent_runs::start(&env.state, thread, codex()).await.unwrap();
}

#[tokio::test]
async fn a_reading_claude_child_of_a_plan_conversation_is_not_put_in_plan_mode() {
    let run = setup().await;
    run.mode("plan").await;
    let (_, name) = run.working(claude()).await;
    let spec = run.env.engine.spec(&name).unwrap();
    assert_eq!((spec.limits.unwrap().access, spec.perm_mode.as_str()), (Access::Read, "default"));
}

#[tokio::test]
async fn codex_on_its_managed_profile_is_refused_below_full_before_any_process() {
    let run = setup().await;
    run.env.state.models.lock().await["codex probe"].lock().await.as_mut().unwrap().1.full_only = true;
    let said = "Codex on this computer only runs with its managed profile: ask for full";
    for mode in ["default", "plan"] {
        run.mode(mode).await;
        let why = refusal(agent_runs::start(&run.env.state, run.thread, codex()).await);
        assert!(why.ends_with(&format!("{said}, which this conversation cannot give")), "{why}");
    }
    run.no_process();
    run.mode("auto").await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, Ask { access: Some(Access::Read), ..codex() }).await);
    assert!(why.ends_with(said), "{why}");
    run.no_process();
    let (id, name) = run.working(codex()).await;
    let limits = run.env.engine.spec(&name).unwrap().limits.unwrap();
    assert_eq!((run.row(id).await.access.as_str(), limits.access, limits.managed), ("full", Access::Full, true));
    run.sql("UPDATE threads SET engine = 'codex'").await;
    let (_, name) = run.working(codex()).await;
    let limits = run.env.engine.spec(&name).unwrap().limits.unwrap();
    assert_eq!((limits.access, limits.managed), (Access::Full, false));
}

#[tokio::test]
async fn a_full_codex_run_of_an_automatic_conversation_takes_no_message_once_it_asks() {
    let mut run = setup().await;
    run.env.state.runs = Arc::new(Shared::new(run.memory.clone(), Duration::from_secs(60)));
    run.env.state.models.lock().await["codex probe"].lock().await.as_mut().unwrap().1.full_only = true;
    let (id, name) = run.working(codex()).await;
    run.answer(&name, "done");
    run.reaches(id, "done").await;
    run.mode("default").await;
    let why = agent_runs::send(&run.env.state, run.thread, id, "write it").await.unwrap_err().to_string();
    assert!(why.contains("access full, above what this conversation can give now: read"), "{why}");
    assert_eq!((run.row(id).await.state.as_str(), run.env.engine.sent(&name).len()), ("done", 1));
}

#[tokio::test]
async fn an_antigravity_child_is_full_or_nothing() {
    let run = setup().await;
    run.sql("UPDATE threads SET engine = 'codex'").await;
    let why = refusal(agent_runs::start(&run.env.state, run.thread, agy(Some(Access::Work))).await);
    assert!(why.ends_with("Antigravity cannot be limited: ask for full"), "{why}");
    run.no_process();
    let (id, name) = run.working(agy(None)).await;
    let limits = run.env.engine.spec(&name).unwrap().limits.unwrap();
    assert_eq!((limits.access, limits.network), (Access::Full, true));
    run.answer(&name, "done");
    run.reaches(id, "done").await;
    wait_for("the process being stopped", async || !run.alive(&name).await).await;
    run.sql("UPDATE threads SET engine = 'claude-code'").await;
    let why = agent_runs::send(&run.env.state, run.thread, id, "more").await.unwrap_err().to_string();
    assert!(why.ends_with("Antigravity cannot be limited: ask for full, which this conversation cannot give"), "{why}");
}

#[tokio::test]
async fn a_blocked_start_of_a_sub_agent_says_the_computer_may_be_busy() {
    let run = setup().await;
    run.env.engine.set_block_start(true);
    let started = run.start(codex()).await;
    let row = run.reaches(started.id, "failed").await;
    assert_eq!(row.fail_text.as_deref(), Some("worker produced no transcript (trust dialog or crash); the computer may be busy, try again"));
}
