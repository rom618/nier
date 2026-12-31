//! What the sub-agents Nier starts cost an API key: the figure their own engine gives, in Stats and `/cost`.

mod common;

use axum::body::Body;
use axum::http::Request;
use common::{Env, env_with, wait_for};
use nier::db::agent_runs as q;
use nier::db::now_ms;
use nier::engine::profile::probe::EngineState;
use nier::engine::{EngineEventKind, EngineKind};
use nier::services::agent_rules;
use nier::services::agent_runs::{self, Ask, Memory, Shared};
use nier::services::models::{Answer, ModelChoice};
use nier::services::usage::{AboutCost, TopicCost};
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tower::ServiceExt;

struct Plenty;

impl Memory for Plenty {
    fn memory(&self) -> io::Result<(u64, u64)> {
        Ok((1 << 40, 1 << 39))
    }

    fn used_by(&self, _pid: u32) -> io::Result<u64> {
        Ok(0)
    }
}

struct Run {
    id: i64,
    name: String,
    /// What a Claude Code run's status line signs with.
    token: Option<String>,
}

async fn setup(api_key: bool) -> (Env, i64) {
    let mut env = env_with(|c| {
        c.stuck_secs = 3600;
        c.usage = nier::config::UsageConfig::None;
    })
    .await;
    env.state.runs = Arc::new(Shared::new(Arc::new(Plenty), Duration::from_millis(100)));
    env.state.agent_rules = Arc::new(agent_rules::parse(&json!({"settings": {"subagents.ask": "never"}}).to_string()).unwrap());
    env.state.accounts.api_key.store(api_key, Ordering::Relaxed);
    for (key, model) in [("codex", "gpt-6-astra"), ("codex probe", "gpt-6-astra"), ("claude-code probe", "sonnet")] {
        let models = vec![ModelChoice { id: model.into(), label: model.into(), group: "main".into(), provider: None }];
        let answer = Answer { state: EngineState::Ready, models: Ok(models), full_only: false };
        env.state.models.lock().await.insert(key.to_string(), Arc::new(tokio::sync::Mutex::new(Some((Instant::now(), answer)))));
    }
    let thread = env.new_thread("job").await;
    (env, thread)
}

/// A run whose engine took its task and has not answered yet.
async fn working(env: &Env, thread: i64, engine: EngineKind) -> Run {
    env.engine.set_silent(true);
    let model = if engine == EngineKind::Codex { "gpt-6-astra" } else { "sonnet" };
    let ask = Ask { title: "look".into(), task: "look around".into(), engine, model: model.into(), effort: None, access: None, network: false, folder: None, user_words: None };
    let id = agent_runs::start(&env.state, thread, ask).await.unwrap().id;
    let row = async || q::get(&env.state.pool, id).await.unwrap().unwrap();
    let name = nier::engine::multi::run_name(&row().await.engine, id);
    env.wait_sent(&name, 1).await;
    wait_for("the run being started", async || row().await.session_id.is_some() && !env.state.runs.is_starting(id)).await;
    let token = env.engine.spec(&name).unwrap().env.first().map(|(_, token)| token.clone());
    Run { id, name, token }
}

async fn used(env: &Env, thread: i64, run: &Run, model: &str, output: i64) {
    let kind = EngineEventKind::Usage { model: model.into(), input: 0, cache_write: 0, cache_read: 0, output, message_id: "m".into() };
    env.engine.push(&run.name, kind);
    wait_for("the usage being kept", async || q::sums(&env.state.pool, thread).await.unwrap().iter().any(|s| s.run_id == run.id)).await;
}

async fn finish(env: &Env, run: &Run) {
    env.engine.push(&run.name, EngineEventKind::AssistantText { text: "done".into(), message_id: None, stop_reason: None });
    env.engine.push(&run.name, EngineEventKind::TurnEnd);
    wait_for("the run being done", async || q::get(&env.state.pool, run.id).await.unwrap().unwrap().state == "done").await;
}

async fn agent_call(env: &Env, token: &str, path: &str, body: Value) -> u16 {
    let request = Request::post(path).header("x-nier-worker", token).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    nier::internal::router(env.state.clone()).oneshot(request).await.unwrap().status().as_u16()
}

/// What `nier hook status` posts for the run's own Claude Code.
async fn status_line(env: &Env, run: &Run, cost_usd: f64) -> u16 {
    let body = json!({"model_id": "claude-sonnet-5-6", "model_name": "Sonnet", "effort": "", "ctx_used": 10, "ctx_size": 100, "ctx_pct": 10.0, "cache_warm": false, "cache_expires_at": null, "cost_usd": cost_usd,
        "rate_limits": {"five_hour": {"used_percentage": 23.5, "resets_at": now_ms() / 1000 + 3600}}});
    agent_call(env, run.token.as_deref().unwrap(), "/internal/status", body).await
}

async fn group(env: &Env, key: &str) -> Value {
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    v["page"]["groups"].as_array().unwrap().iter().find(|g| g["key"] == key).cloned().unwrap_or(Value::Null)
}

async fn money(env: &Env, thread: i64) -> Vec<f64> {
    let topic = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id;
    match env.state.usage.topic_cost(&env.state, topic, now_ms()).await.unwrap() {
        TopicCost::About { costs, .. } => costs.iter().filter_map(|c| match c { AboutCost::Money { usd } => Some(*usd), _ => None }).collect(),
        _ => Vec::new(),
    }
}

#[tokio::test]
async fn a_claude_code_run_still_going_shows_what_its_engine_says_it_cost() {
    let (env, thread) = setup(true).await;
    let run = working(&env, thread, EngineKind::ClaudeCode).await;
    for usd in [0.4, 1.25, 1.25] {
        assert_eq!(status_line(&env, &run, usd).await, 200);
    }
    assert_eq!(q::get(&env.state.pool, run.id).await.unwrap().unwrap().state, "running");
    let claude = group(&env, "claude").await;
    assert_eq!((claude["about"].as_str(), claude["week_eur"].as_f64(), claude["topics"][0]["name"].as_str(), claude["topics"][0]["eur"].as_f64()), (Some("money"), Some(1.25), Some("job"), Some(1.25)), "{claude}");
    assert_eq!(money(&env, thread).await, [1.25]);
    let token = run.token.as_deref().unwrap();
    assert_eq!(agent_call(&env, token, "/internal/permission", json!({"tool_name": "Bash"})).await, 401);
}

#[tokio::test]
async fn each_engine_s_finished_run_counts_with_what_its_engine_reports() {
    let (env, thread) = setup(true).await;
    let claude_run = working(&env, thread, EngineKind::ClaudeCode).await;
    used(&env, thread, &claude_run, "claude-sonnet-5-6", 100).await;
    assert_eq!(status_line(&env, &claude_run, 0.75).await, 200);
    finish(&env, &claude_run).await;
    let codex_run = working(&env, thread, EngineKind::Codex).await;
    assert_eq!(codex_run.token, None);
    used(&env, thread, &codex_run, "gpt-6-astra", 40).await;
    finish(&env, &codex_run).await;

    let claude = group(&env, "claude").await;
    assert_eq!((claude["week_eur"].as_f64(), claude["topics"][0]["models"][0]["eur"].as_f64()), (Some(0.75), Some(0.75)), "{claude}");
    let codex = group(&env, "codex").await;
    assert_eq!((codex["tokens"].as_i64(), codex["total_eur"].as_f64(), codex["topics"][0]["name"].as_str()), (Some(40), None, Some("job")), "{codex}");
    assert_eq!(money(&env, thread).await, [0.75]);
}

#[tokio::test]
async fn a_run_counts_once_when_its_session_file_is_scanned_twice() {
    let (env, thread) = setup(true).await;
    let run = working(&env, thread, EngineKind::ClaudeCode).await;
    used(&env, thread, &run, "claude-sonnet-5-6", 100).await;
    assert_eq!(status_line(&env, &run, 0.75).await, 200);
    let row = q::get(&env.state.pool, run.id).await.unwrap().unwrap();
    let session = row.session_id.unwrap();
    let dir = env.state.config.claude_projects_dir.join("-work");
    std::fs::create_dir_all(&dir).unwrap();
    let usage = json!({"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 100});
    let line = json!({"type": "assistant", "cwd": row.cwd, "timestamp": "2026-12-20T10:04:00.000Z", "message": {"id": "m1", "model": "claude-sonnet-5-6", "content": [{"type": "text", "text": "ok"}], "usage": usage}});
    std::fs::write(dir.join(format!("{session}.jsonl")), format!("{line}\n")).unwrap();
    for _ in 0..2 {
        let (s, v) = env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": false}))).await;
        assert_eq!(s, 200, "{v}");
    }
    assert_eq!(status_line(&env, &run, 0.75).await, 200);
    let listed: (String, String) = sqlx::query_as("SELECT origin, path FROM transcripts WHERE session_id = ?").bind(&session).fetch_one(&env.state.pool).await.unwrap();
    assert!(listed.0 == "nier" && !listed.1.is_empty(), "the scan found the run's file: {listed:?}");
    let from_files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM file_usage").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(from_files, 0);
    assert_eq!(group(&env, "claude").await["week_eur"].as_f64(), Some(0.75));
    assert_eq!(money(&env, thread).await, [0.75]);
}

#[tokio::test]
async fn a_subscription_keeps_nothing_of_a_run_s_status_line() {
    let (env, thread) = setup(false).await;
    let run = working(&env, thread, EngineKind::ClaudeCode).await;
    used(&env, thread, &run, "claude-sonnet-5-6", 100).await;
    status_line(&env, &run, 0.75).await;
    for table in ["engine_costs", "engine_cost_last", "limit_readings"] {
        let rows: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}"))).fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(rows, 0, "{table}");
    }
    let claude = group(&env, "claude").await;
    assert_eq!((claude["about"].as_str(), claude["total_eur"].as_f64(), claude["tokens"].as_i64()), (None, None, Some(100)), "{claude}");
    assert!(money(&env, thread).await.is_empty());
}
