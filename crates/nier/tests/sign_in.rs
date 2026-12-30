//! A plain sign-in, with a fake `claude`: no test here starts the real tool.
#![cfg(unix)]
mod common;
use async_trait::async_trait;
use nier::AppState;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::config::UsageConfig;
use nier::error::{ServiceError, ServiceResult};
use nier::services::stats::ThreadAccount;
use nier::services::usage::router::Router;
use nier::services::usage::sign_in::{SignIn, SignInReader};
use nier::services::usage::{AccountState, AccountUsage, EngineUsage, Limits, StatsView, TopicCost, UsageFrom, UsageSource};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const SIGNED_IN: &str = r#"echo '{"loggedIn": true, "authMethod": "claude.ai", "email": "sam@example.com"}'"#;

async fn env_with_claude(body: &str) -> (common::Env, tempfile::TempDir) {
    let tools = tempfile::tempdir().unwrap();
    let claude = common::programs::fake_program(tools.path(), "claude", body);
    let env = common::env_with(|c| {
        c.usage = UsageConfig::None;
        c.sign_in_readers = true;
        c.claude_bin = claude.display().to_string();
    })
    .await;
    (env, tools)
}

/// The sign-in is checked in the background: ask until the answer names an account.
async fn read(env: &common::Env) -> Value {
    for _ in 0..200 {
        let (s, v) = env.call("GET", "/api/usage", None).await;
        assert_eq!(s, 200, "{v}");
        if v["engines"][0]["accounts"][0].is_object() {
            return v["engines"][0].clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no account");
}

async fn status_line(env: &common::Env) -> SocketCaller {
    let thread = env.new_thread("garden").await;
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (77, ?, 'claude-code', 'nier-77', ?, 'warm', 1, 1)")
        .bind(thread)
        .bind(token_hash("tok-garden"))
        .execute(&env.state.pool)
        .await
        .unwrap();
    let socket = env.state.config.socket_path.clone();
    let (state, path) = (env.state.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    SocketCaller { socket, token: "tok-garden".into() }
}

async fn send_status(caller: &SocketCaller, rate_limits: Option<Value>) {
    let mut body = json!({"model_id": "claude-opus-5-5", "model_name": "Opus", "effort": "", "ctx_used": 10, "ctx_size": 100, "ctx_pct": 10.0, "cache_warm": false, "cache_expires_at": null, "answered": true});
    if let Some(limits) = rate_limits {
        body["rate_limits"] = limits;
    }
    let (s, v) = caller.call("POST", "/internal/status", Some(body)).await.unwrap();
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn the_cost_figure_of_a_status_line_is_kept_with_an_api_key_and_never_with_a_subscription() {
    for (sign_in, rows) in [(SIGNED_IN, 0_i64), (r#"echo '{"loggedIn": true, "authMethod": "api_key"}'"#, 1)] {
        let (env, _tools) = env_with_claude(sign_in).await;
        let caller = status_line(&env).await;
        sqlx::query("UPDATE workers SET session_id = 'sess' WHERE id = 77").execute(&env.state.pool).await.unwrap();
        read(&env).await;
        let body = json!({"model_id": "claude-opus-5-5", "model_name": "Opus", "effort": "", "ctx_used": 10, "ctx_size": 100, "ctx_pct": 10.0, "cache_warm": false, "cache_expires_at": null, "cost_usd": 0.75});
        let (s, v) = caller.call("POST", "/internal/status", Some(body)).await.unwrap();
        assert_eq!(s, 200, "{v}");
        let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM engine_costs").fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(kept, rows);
    }
}

#[tokio::test]
async fn a_claude_sign_in_shows_the_limits_its_status_line_gave_and_keeps_them_over_a_restart() {
    let (env, _tools) = env_with_claude(SIGNED_IN).await;
    let caller = status_line(&env).await;
    let claude = read(&env).await;
    assert_eq!((claude["from"].as_str(), claude["left_pct"].as_f64(), claude["why"].as_str()), (Some("sign_in"), None, Some("signed in; Claude gives its limits with its next answer")), "{claude}");

    let now = nier::db::now_ms() / 1000;
    let (hours, week) = (now + 3600, now + 4 * 86_400);
    send_status(&caller, Some(json!({"five_hour": {"used_percentage": 23.5, "resets_at": hours}, "seven_day": {"used_percentage": 38, "resets_at": week}}))).await;
    let claude = read(&env).await;
    assert_eq!((claude["key"].as_str(), claude["left_pct"].as_f64(), claude["status"].as_str(), claude["why"].as_str()), (Some("claude"), Some(62.0), Some("green"), None), "{claude}");
    let account = &claude["accounts"][0];
    assert_eq!((account["name"].as_str(), account["state"]["kind"].as_str(), account["windows"][0]["key"].as_str(), account["windows"][1]["resets_at"].as_i64()), (None, Some("read"), Some("5h"), Some(week * 1000)));
    let read_at = account["read_at"].as_i64().unwrap();
    assert!(!claude.to_string().contains("sam@example.com"));

    send_status(&caller, None).await;
    assert_eq!(read(&env).await["accounts"][0]["read_at"].as_i64(), Some(read_at), "a status without limits leaves the reading");

    let restarted = nier::services::usage::from_config(&env.state.config);
    let after = restarted.usage(&env.state, nier::db::now_ms()).await.unwrap();
    assert_eq!((after[0].left_pct, after[0].accounts[0].read_at), (Some(62.0), Some(read_at)));

    let (_, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!(stats["model"].as_str(), Some("stats"), "{stats}");
    assert_eq!(nier::services::usage::claude_limits::week_reset(&env.state.pool, nier::db::now_ms()).await.unwrap(), Some(week * 1000));
    assert_eq!(nier::services::usage::claude_limits::week_reset(&env.state.pool, week * 1000).await.unwrap(), None, "a week that has reset gives no start");
}

#[tokio::test]
async fn signed_out_an_api_key_and_no_limits_given_say_so_without_a_figure() {
    for (body, kind, why, status) in [
        ("echo '{\"loggedIn\": false, \"authMethod\": \"none\"}'; exit 1", "signed_out", "signed out: run `claude auth login`", "red"),
        ("echo '{\"loggedIn\": true, \"authMethod\": \"api_key\"}'", "api_key", "API key: paid by use, no limit to show", "unknown"),
        ("echo 'settings.json is not valid' >&2; exit 2", "failed", "could not be read: settings.json is not valid", "unknown"),
    ] {
        let (env, _tools) = env_with_claude(body).await;
        sqlx::query("INSERT INTO limit_readings (engine, window_key, used_pct, resets_at, read_at) VALUES ('claude', '7d', 10, 4000000000000, 1)").execute(&env.state.pool).await.unwrap();
        env.call("GET", "/api/usage", None).await;
        common::wait_for(kind, async || {
            let (_, v) = env.call("GET", "/api/usage", None).await;
            v["engines"][0]["accounts"][0]["state"]["kind"] == kind || kind == "failed" && v["engines"][0]["accounts"][0]["state"]["kind"] == "read"
        })
        .await;
        if kind == "failed" {
            sqlx::query("DELETE FROM limit_readings").execute(&env.state.pool).await.unwrap();
        }
        let claude = read(&env).await;
        assert_eq!((claude["accounts"][0]["state"]["kind"].as_str(), claude["why"].as_str(), claude["left_pct"].as_f64(), claude["status"].as_str()), (Some(kind), Some(why), None, Some(status)), "{claude}");
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM limit_readings").fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(left, i64::from(kind == "api_key"), "readings are deleted on a sign-out");
    }

    let (env, _tools) = env_with_claude(SIGNED_IN).await;
    let caller = status_line(&env).await;
    send_status(&caller, None).await;
    let claude = read(&env).await;
    assert_eq!(claude["why"].as_str(), Some("this sign-in gives no limits (a proxy, or a managed status line)"), "{claude}");
}

#[tokio::test]
async fn a_slow_sign_in_check_holds_nothing_up_and_a_missing_claude_lists_no_engine() {
    let (env, _tools) = env_with_claude("sleep 20").await;
    let asked = std::time::Instant::now();
    let (s, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"engines": []})));
    assert!(asked.elapsed() < Duration::from_secs(5));

    let env = common::env_with(|c| {
        c.usage = UsageConfig::None;
        c.sign_in_readers = true;
        c.claude_bin = c.scratch_dir.join("no-claude").display().to_string();
    })
    .await;
    for _ in 0..3 {
        let (s, v) = env.call("GET", "/api/usage", None).await;
        assert_eq!((s.as_u16(), v), (200, json!({"engines": []})));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct Service(Option<Vec<&'static str>>);

#[async_trait]
impl UsageSource for Service {
    fn name(&self) -> &'static str {
        "meter"
    }
    async fn usage(&self, _: &AppState, now_ms: i64) -> ServiceResult<Vec<EngineUsage>> {
        let keys = self.0.as_ref().ok_or_else(|| ServiceError::Internal("meter: timeout".into()))?;
        Ok(keys.iter().map(|k| EngineUsage::of_accounts(k, UsageFrom::Proxy, Vec::new(), now_ms)).collect())
    }
    async fn stats(&self, _: &AppState, _: i64) -> ServiceResult<StatsView> {
        Err(ServiceError::NotFound)
    }
    async fn thread_accounts(&self, _: &AppState, _: i64) -> ServiceResult<Vec<ThreadAccount>> {
        Ok(Vec::new())
    }
    async fn topic_cost(&self, _: &AppState, _: i64, _: i64) -> ServiceResult<TopicCost> {
        Err(ServiceError::NotFound)
    }
    async fn limits(&self, _: i64) -> Result<Limits, String> {
        Err("no".into())
    }
    fn engines(&self) -> &'static [&'static str] {
        &["claude"]
    }
}

struct Reader(&'static str, Arc<AtomicUsize>);

#[async_trait]
impl SignInReader for Reader {
    fn key(&self) -> &'static str {
        self.0
    }
    async fn read(&self, _: &AppState, _: i64) -> Option<AccountUsage> {
        self.1.fetch_add(1, Ordering::Relaxed);
        Some(AccountUsage { name: None, state: AccountState::Waiting, windows: Vec::new(), read_at: None })
    }
}

#[tokio::test]
async fn an_engine_of_the_usage_service_is_never_also_read_from_the_sign_in() {
    let env = common::env().await;
    for (service, said, claude_reads) in [
        (Service(Some(vec!["claude"])), [("claude", UsageFrom::Proxy), ("codex", UsageFrom::SignIn)], 0),
        (Service(None), [("claude", UsageFrom::Proxy), ("codex", UsageFrom::SignIn)], 0),
        (Service(Some(vec!["antigravity"])), [("claude", UsageFrom::SignIn), ("antigravity", UsageFrom::Proxy)], 1),
    ] {
        let (claude, codex) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut readers: Vec<Arc<dyn SignInReader>> = vec![Arc::new(Reader("claude", claude.clone()))];
        if claude_reads == 0 {
            readers.push(Arc::new(Reader("codex", codex.clone())));
        }
        let failing = service.0.is_none();
        let engines = Router::new(Some(Arc::new(service)), SignIn::new(readers)).usage(&env.state, 0).await.unwrap();
        assert_eq!(engines.iter().map(|e| (e.key.as_str(), e.from)).collect::<Vec<_>>(), said);
        assert_eq!(claude.load(Ordering::Relaxed), claude_reads);
        if failing {
            assert_eq!(engines[0].why.as_deref(), Some("could not be read: the usage service did not answer: meter: timeout"));
            assert_eq!(engines[0].left_pct, None);
        }
    }
}

#[tokio::test]
async fn a_limit_is_dated_by_its_model_call_and_an_older_one_does_not_replace_it() {
    let (env, _tools) = env_with_claude(SIGNED_IN).await;
    let caller = status_line(&env).await;
    let week = nier::db::now_ms() / 1000 + 4 * 86_400;
    let send = |used: i64, called: i64| {
        let caller = &caller;
        async move {
            let body = json!({"model_id": "claude-opus-5-5", "model_name": "Opus", "effort": "", "ctx_used": 10, "ctx_size": 100, "ctx_pct": 10.0, "cache_warm": true, "cache_expires_at": called + 3_600_000, "cache_ttl_ms": 3_600_000, "answered": true, "rate_limits": {"seven_day": {"used_percentage": used, "resets_at": week}}});
            let (s, v) = caller.call("POST", "/internal/status", Some(body)).await.unwrap();
            assert_eq!(s, 200, "{v}");
        }
    };
    let now = nier::db::now_ms();
    send(50, now - 10 * 60_000).await;
    let account = read(&env).await["accounts"][0].clone();
    assert_eq!(account["read_at"].as_i64(), Some(now - 10 * 60_000), "{account}");
    send(20, now - 30 * 60_000).await;
    let claude = read(&env).await;
    assert_eq!((claude["left_pct"].as_f64(), claude["accounts"][0]["read_at"].as_i64()), (Some(50.0), Some(now - 10 * 60_000)), "{claude}");
}
