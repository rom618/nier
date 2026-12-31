mod common;
use nier::db::transcripts as tq;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;

async fn env() -> common::Env {
    let env = common::env().await;
    let private = env.dir.path().join("private");
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", private.display())).unwrap();
    env
}

fn file(env: &common::Env, session: &str, agent: &str) -> PathBuf {
    let dir = env.state.config.claude_projects_dir.join("-work");
    let path = if agent.is_empty() { dir.join(format!("{session}.jsonl")) } else { dir.join(session).join("subagents").join(format!("agent-{agent}.jsonl")) };
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

fn answer(cwd: &str, id: &str, output: i64) -> String {
    let usage = json!({"input_tokens": 100, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 3, "output_tokens": output});
    format!("{}\n", json!({"type": "assistant", "cwd": cwd, "timestamp": chrono(), "message": {"id": id, "model": "claude-opus-5-5", "content": [{"type": "text", "text": "ok"}], "usage": usage}}))
}

fn chrono() -> String {
    "2026-12-20T10:04:00.000Z".into()
}

fn append(path: &PathBuf, text: &str) {
    std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

async fn scan(env: &common::Env) {
    let (s, v) = env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
}

/// (rows, output tokens) kept for one session file.
async fn kept(env: &common::Env, session: &str, agent: &str) -> (i64, i64) {
    sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(f.output), 0) FROM file_usage f JOIN transcripts x ON x.id = f.transcript_id WHERE x.session_id = ? AND x.agent_id = ?").bind(session).bind(agent).fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn two_scans_count_a_session_file_once_and_an_appended_answer_adds_only_itself() {
    let env = env().await;
    let path = file(&env, "term", "");
    append(&path, &answer("/w", "m1", 5));
    scan(&env).await;
    scan(&env).await;
    assert_eq!(kept(&env, "term", "").await, (1, 5));
    append(&path, &answer("/w", "m2", 7));
    scan(&env).await;
    assert_eq!(kept(&env, "term", "").await, (1, 12));
    let row: (i64, i64, i64, i64, i64) = sqlx::query_as("SELECT slot, input, cache_write, cache_read, output FROM file_usage").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(row, (1_797_760_800_000, 200, 40, 6, 12));
}

#[tokio::test]
async fn an_answer_cut_between_two_scans_or_half_written_counts_once() {
    let env = env().await;
    let path = file(&env, "term", "");
    let line = answer("/w", "m1", 5);
    append(&path, &line);
    append(&path, &line[..40]);
    scan(&env).await;
    append(&path, &line[40..]);
    scan(&env).await;
    assert_eq!(kept(&env, "term", "").await, (1, 5));
}

#[tokio::test]
async fn a_file_shorter_than_what_was_read_is_counted_again_from_its_start() {
    let env = env().await;
    let path = file(&env, "term", "");
    append(&path, &format!("{}{}", answer("/w", "m1", 5), answer("/w", "m2", 7)));
    scan(&env).await;
    std::fs::write(&path, answer("/w", "m3", 9)).unwrap();
    scan(&env).await;
    assert_eq!(kept(&env, "term", "").await, (1, 9));
}

fn rollout(env: &common::Env, id: &str, parent: Option<&str>, totals: &[i64]) -> PathBuf {
    let dir = env.state.config.codex_sessions_dirs[0].join("2026").join("12").join("20");
    std::fs::create_dir_all(&dir).unwrap();
    let source = parent.map_or(json!("cli"), |p| json!({"subagent": {"thread_spawn": {"parent_thread_id": p}}}));
    let mut text = format!("{}\n{}\n", json!({"type": "session_meta", "payload": {"id": id, "cwd": "/w", "source": source}}), json!({"type": "turn_context", "payload": {"model": "gpt-6-astra"}}));
    for total in totals {
        text += &format!("{}\n", json!({"timestamp": chrono(), "type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"total_tokens": total}, "last_token_usage": {"input_tokens": 10, "output_tokens": 4}}}}));
    }
    let path = dir.join(format!("rollout-{id}.jsonl"));
    std::fs::write(&path, text).unwrap();
    path
}

#[tokio::test]
async fn a_codex_sub_agent_and_its_own_are_filed_under_the_session_at_the_top() {
    let env = env().await;
    rollout(&env, "top", None, &[14]);
    rollout(&env, "kid", Some("top"), &[14, 14, 28]);
    rollout(&env, "grandkid", Some("kid"), &[14]);
    rollout(&env, "orphan", Some("gone"), &[14]);
    scan(&env).await;
    let filed: Vec<(String, String)> = sqlx::query_as("SELECT session_id, agent_id FROM transcripts ORDER BY session_id, agent_id").fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(filed, [("orphan".into(), "".into()), ("top".into(), "".into()), ("top".into(), "grandkid".into()), ("top".into(), "kid".into())]);
    assert_eq!(kept(&env, "top", "kid").await, (1, 8), "a repeated record counts once");
    let model: String = sqlx::query_scalar("SELECT DISTINCT model FROM file_usage").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(model, "gpt-6-astra");
}

#[tokio::test]
async fn a_codex_sub_agent_listed_on_its_own_before_keeps_its_row() {
    let env = env().await;
    let path = rollout(&env, "kid", Some("top"), &[14]);
    scan(&env).await;
    let before: i64 = sqlx::query_scalar("SELECT id FROM transcripts WHERE session_id = 'kid'").fetch_one(&env.state.pool).await.unwrap();
    rollout(&env, "top", None, &[14]);
    scan(&env).await;
    let after: (i64, String) = sqlx::query_as("SELECT id, path FROM transcripts WHERE session_id = 'top' AND agent_id = 'kid'").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(after, (before, path.to_string_lossy().into_owned()));
}

#[tokio::test]
async fn the_main_file_of_a_nier_session_gives_no_row_while_its_sub_agent_does() {
    let env = env().await;
    let thread = env.new_thread("garden").await;
    tq::upsert_nier(&env.state.pool, "claude-code", "mine", 1, thread, "/w", nier::db::now_ms()).await.unwrap();
    append(&file(&env, "mine", ""), &answer("/w", "n1", 5));
    append(&file(&env, "mine", "a1"), &answer("/w", "s1", 6));
    scan(&env).await;
    assert_eq!(kept(&env, "mine", "").await, (0, 0));
    assert_eq!(kept(&env, "mine", "a1").await, (1, 6));
}

#[tokio::test]
async fn an_answer_a_plugin_wrote_is_no_part_of_claudes_meter_and_has_its_own_group() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let now = nier::db::now_ms();
    let thread = env.new_thread("garden").await;
    let folder = env.topic_folder("garden").await;
    for (agent, id, output) in [("hooked", "msg_hook_1", 5), ("plain", "msg_1", 7)] {
        let path = file(&env, "term", agent);
        let answered = answer(&folder.to_string_lossy(), id, output).replace(&chrono(), &time_of(&env, now).await);
        append(&path, &answered);
        std::fs::write(path.with_extension("meta.json"), json!({"agentType": "x:large"}).to_string()).unwrap();
    }
    scan(&env).await;
    let models: Vec<(String, String)> = sqlx::query_as("SELECT x.agent_id, f.model FROM file_usage f JOIN transcripts x ON x.id = f.transcript_id ORDER BY x.agent_id").fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(models, [("hooked".into(), "plugin:large".into()), ("plain".into(), "claude-opus-5-5".into())]);
    let shared = nier::db::usage_slices::since(&env.state.pool, "claude-code", 0, false).await.unwrap();
    assert_eq!(shared.iter().map(|r| (r.model.as_str(), r.output)).collect::<Vec<_>>(), [("claude-opus-5-5", 7)]);
    sqlx::query("UPDATE transcripts SET origin = 'nier', state = 'linked', thread_id = ?, topic_id = (SELECT topic_id FROM threads WHERE id = ?)").bind(thread).bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    let groups: Vec<_> = v["page"]["groups"].as_array().unwrap().iter().map(|g| (g["key"].as_str().unwrap(), g["label"].as_str().unwrap(), g["topics"][0]["models"][0]["model"].as_str().unwrap())).collect();
    assert_eq!(groups, [("claude", "Claude", "opus"), ("plugin", "Plug-in agents", "large")]);
}

/// The UTC time of `ms`, as a session file writes it.
async fn time_of(env: &common::Env, ms: i64) -> String {
    sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ? / 1000, 'unixepoch')").bind(ms).fetch_one(&env.state.pool).await.unwrap()
}
