mod common;
use nier::services::{warming, workers};
use serde_json::json;
use std::time::Duration;

const MIN: i64 = 60_000;

async fn warm_worker(env: &common::Env, ctx: i64) -> (i64, std::sync::Arc<nier::services::workers::Running>) {
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let running = env.state.workers.get(t).unwrap();
    let mut ready = false;
    let mut seen = (0, 0);
    let mut stable = 0;
    for _ in 0..1000 {
        {
            let s = running.status_for_tests();
            let now = (s.last_activity, s.context_tokens);
            if s.session_id.is_some() && !s.working && s.context_tokens > 0 && now == seen {
                stable += 1;
            } else {
                stable = 0;
            }
            seen = now;
        }
        if stable >= 10 {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready, "worker never settled with a session id");
    running.status_for_tests().context_tokens = ctx;
    (t, running)
}

fn fake_mod(dir: std::path::PathBuf, reply_ok: bool) {
    fake_mod_answering(dir, if reply_ok { json!({"ok": true, "cache_read": 120000, "input": 5, "output": 4}) } else { json!({"ok": false, "reason": "busy"}) });
}

/// Answers every request with `answer` under its id, and keeps what was asked.
fn fake_mod_answering(dir: std::path::PathBuf, answer: serde_json::Value) -> std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.filter_map(|e| e.ok()) {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "request") {
                        let body: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_default()).unwrap_or_default();
                        let _ = std::fs::remove_file(&p);
                        let mut reply = answer.clone();
                        reply["id"] = body["id"].clone();
                        seen.lock().unwrap().push(body);
                        let _ = std::fs::write(p.with_extension("answer"), reply.to_string());
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    });
    asked
}

fn fresh_limits(env: &common::Env, now: i64) {
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":20}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
}

fn set_idle(running: &workers::Running, idle_ms: i64, now: i64) {
    let mut s = running.status_for_tests();
    s.last_activity = now - idle_ms;
    s.last_growth = now - idle_ms;
    s.last_usage = now - idle_ms;
    s.last_warm = 0;
    s.warm_ok_at = 0;
}

#[tokio::test]
async fn a_medium_idle_worker_is_warmed_through_a_request_file_and_recorded() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 1);
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["ok"], true);
    assert_eq!(rows[0]["cache_read"], 120000);
    assert_eq!(rows[0]["session_id"], format!("session-nier-1"));
    assert_eq!(warming::tick(&env.state, now + 10 * MIN).await, 0);
    fresh_limits(&env, now + 56 * MIN);
    assert_eq!(warming::tick(&env.state, now + 56 * MIN).await, 1);
    let events = env.events(t).await;
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn a_worker_found_again_after_a_restart_is_warmed_by_its_own_context() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, _) = warm_worker(&env, 10_000).await;
    env.engine.set_context("nier-1", "claude-opus-5-5", 120_000);
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    let running = fresh.workers.get(t).unwrap();
    assert_eq!(running.status_for_tests().context_tokens, 0);
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&fresh, now).await, 1);
}

#[tokio::test]
async fn small_busy_blocked_late_and_guarded_workers_are_not_warmed() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 10_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    running.status_for_tests().context_tokens = 120_000;
    running.status_for_tests().working = true;
    let reads = env.engine.context_reads();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert_eq!(env.engine.context_reads(), reads + 2);
    running.status_for_tests().working = false;
    set_idle(&running, 3 * 60 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    set_idle(&running, 56 * MIN, now);
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":95}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":20}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'question', '{}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    sqlx::query("UPDATE pending SET answered = 2").execute(&env.state.pool).await.unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 1);
}

#[tokio::test]
async fn failed_or_unanswered_warmups_are_recorded_as_failures() {
    let env = common::env_with(|c| c.warm_wait_secs = 3).await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert!(!env.state.config.warm_dir.join("session-nier-1.request").exists());
    fake_mod(env.state.config.warm_dir.clone(), false);
    set_idle(&running, 57 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    let reasons: Vec<_> = rows.as_array().unwrap().iter().map(|r| r["reason"].as_str().unwrap().to_string()).collect();
    assert_eq!(reasons, vec!["busy", "no answer from the session"]);
}

async fn swept(env: &common::Env, now: i64) -> usize {
    workers::sweep_once(&env.state, now).await.swapped
}

async fn marker(env: &common::Env, thread: i64) -> serde_json::Value {
    env.events(thread).await.into_iter().find(|e| e["kind"] == "marker").expect("a swap marker")["body"].clone()
}

#[tokio::test]
async fn an_idle_worker_that_is_not_warmed_is_summarized_before_its_cache_expires() {
    for (context, limits) in [(10_000, true), (120_000, false), (300_000, false)] {
        let env = common::env().await;
        let (t, running) = warm_worker(&env, context).await;
        let now = nier::db::now_ms();
        if limits {
            fresh_limits(&env, now);
        }
        set_idle(&running, 54 * MIN, now);
        assert_eq!(swept(&env, now).await, 0, "{context}");
        set_idle(&running, 55 * MIN, now);
        assert_eq!(swept(&env, now).await, 1, "{context}");
        assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
    }
}

#[tokio::test]
async fn a_warmed_worker_is_kept_until_its_window_ends_and_then_summarized() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(swept(&env, now).await, 0, "the warm-up is still to come");
    assert_eq!(warming::tick(&env.state, now).await, 1);
    assert_eq!(swept(&env, now).await, 0);
    fresh_limits(&env, now + 55 * MIN);
    assert_eq!(swept(&env, now + 55 * MIN).await, 0, "111 minutes idle, the next warm-up is due");
    assert_eq!(warming::tick(&env.state, now + 55 * MIN).await, 1);
    assert_eq!(swept(&env, now + 63 * MIN).await, 0, "119 minutes idle");
    assert_eq!(swept(&env, now + 65 * MIN).await, 1);
    assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
}

#[tokio::test]
async fn a_failed_warm_up_gives_a_summary_while_the_cache_is_still_warm() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), false);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert_eq!(swept(&env, now).await, 1);
    assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
}

#[tokio::test]
async fn limits_lost_after_a_warm_up_give_a_summary_at_the_next_look() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 1);
    std::fs::remove_file(&env.state.config.rate_limits_path).unwrap();
    assert_eq!(swept(&env, now + 30 * MIN).await, 0, "the cache is warm and nothing is due yet");
    assert_eq!(swept(&env, now + 56 * MIN).await, 1);
    assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
}

/// The worker stopped with nothing asked of the model, and the next message starts from the record without a bug report.
async fn assert_dropped_cold(env: &common::Env, thread: i64, pasted: usize, now: i64) {
    assert_eq!(swept(env, now).await, 1);
    assert!(env.state.workers.get(thread).is_none());
    assert_eq!(env.engine.sent("nier-1").len(), pasted, "nothing was pasted into the cold session");
    let body = marker(env, thread).await;
    assert_eq!((body["text"].as_str(), body["cold"].as_bool(), body["session_id"].as_str()), (Some("Restarted from the record (the previous agent wrote no summary)"), Some(true), Some("session-nier-1")));
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 120_000, Some(nier::db::now_ms()));
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "back"}))).await;
    env.wait_events(thread, 5).await;
    let next = env.engine.spec("nier-2").unwrap();
    assert!(next.resume.is_none() && next.bootstrap.is_some());
    assert!(env.sink.kinds().is_empty(), "{:?}", env.sink.kinds());
}

#[tokio::test]
async fn a_worker_woken_on_a_cold_cache_stops_without_a_model_call() {
    let env = common::env().await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 5 * 60 * MIN, now);
    assert_dropped_cold(&env, t, env.engine.sent("nier-1").len(), now).await;
    env.idle(t).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/resume-full"), None).await;
    assert_eq!(s, 202, "the full session can still be brought back");
}

#[tokio::test]
async fn a_five_minute_cache_is_never_warmed_and_never_summarized() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    running.status_for_tests().cache_ttl_ms = Some(5 * MIN);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    env.sink.reports.lock().unwrap().clear();
    set_idle(&running, 30 * MIN, now);
    assert_eq!(swept(&env, now).await, 0, "a cold cache alone stops nothing before the quiet time");
    set_idle(&running, 55 * MIN, now);
    assert_dropped_cold(&env, t, env.engine.sent("nier-1").len(), now).await;
}

#[tokio::test]
async fn a_worker_with_an_open_question_is_kept_warm_or_cold() {
    let env = common::env().await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'question', '{\"questions\":[]}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    for idle in [56 * MIN, 5 * 60 * MIN] {
        set_idle(&running, idle, now);
        assert_eq!(swept(&env, now).await, 0);
        assert!(env.state.workers.get(t).is_some());
    }
}

#[tokio::test]
async fn a_question_that_does_not_stop_the_agent_does_not_keep_the_worker() {
    let env = common::env().await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'question', '{\"questions\":[],\"no_wait\":true}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    set_idle(&running, 56 * MIN, now);
    assert_eq!(swept(&env, now).await, 1);
}

#[tokio::test]
async fn an_engine_without_warming_restarts_at_the_quiet_time_whatever_its_size() {
    let env = common::env().await;
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 3).await;
    env.idle(t).await;
    let running = env.state.workers.get(t).unwrap();
    running.status_for_tests().context_tokens = 300_000;
    let now = nier::db::now_ms();
    fresh_limits(&env, now);
    let meta = nier::services::live::meta_of(&env.state, &running).await;
    assert_eq!((meta.cache_warm, meta.cache_expires_at, meta.cache_until, meta.warm_until), (false, None, None, None), "pi reports nothing about its cache, so nothing is said of it");
    set_idle(&running, 54 * MIN, now);
    assert_eq!(swept(&env, now).await, 0);
    set_idle(&running, 56 * MIN, now);
    assert_eq!(swept(&env, now).await, 1);
}

fn set_link(env: &common::Env, state: &str) {
    let wifi = env.state.config.net_dir.join("wlan0");
    std::fs::create_dir_all(wifi.join("device")).unwrap();
    std::fs::write(wifi.join("operstate"), state).unwrap();
}

struct FullMeter(std::sync::atomic::AtomicI64);

#[async_trait::async_trait]
impl nier::services::usage::JsonApi for FullMeter {
    async fn get(&self, _: &str) -> Result<serde_json::Value, String> {
        Ok(json!({"pool": {"live": self.0.load(std::sync::atomic::Ordering::Relaxed), "total": 2, "fiveHour": {"usedPct": 100}, "sevenDay": {"usedPct": 40}}}))
    }
}

#[tokio::test]
async fn while_every_account_is_full_no_worker_is_swapped_or_called_stuck() {
    let mut env = common::env_with(|c| c.stuck_secs = 0).await;
    let api = std::sync::Arc::new(FullMeter(0.into()));
    env.state.usage = std::sync::Arc::new(nier::services::stats::Meter::new(api.clone()));
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    warming::refresh_limits(&env.state, now).await;
    set_idle(&running, 125 * MIN, now);
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 0);
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "waits for the reset"}))).await;
    env.settle(t).await;
    assert_eq!(workers::sweep_once(&env.state, now + MIN).await.stuck, 0);
    api.0.store(1, std::sync::atomic::Ordering::Relaxed);
    warming::refresh_limits(&env.state, now + 3 * MIN).await;
    assert_eq!(workers::sweep_once(&env.state, now + 4 * MIN).await.stuck, 1, "a real hang is still reported");
}

#[tokio::test]
async fn an_idle_worker_keeps_its_session_while_the_machine_is_offline() {
    let env = common::env().await;
    let (_, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 125 * MIN, now);
    set_link(&env, "down");
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 0);
    set_link(&env, "up");
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 1);
}

#[tokio::test]
async fn limits_missing_while_offline_are_reported_only_when_they_stay_away_afterwards() {
    let env = common::env().await;
    let now = nier::db::now_ms();
    let count = || env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable);
    set_link(&env, "down");
    warming::refresh_limits(&env.state, now).await;
    set_link(&env, "up");
    warming::refresh_limits(&env.state, now + MIN).await;
    assert_eq!(count(), 0);
    warming::refresh_limits(&env.state, now + 17 * MIN).await;
    assert_eq!(count(), 1);
}

struct PoolMeter(std::sync::Mutex<f64>);

#[async_trait::async_trait]
impl nier::services::usage::JsonApi for PoolMeter {
    async fn get(&self, path: &str) -> Result<serde_json::Value, String> {
        if path == "/api/statusline" {
            return Ok(json!({"pool": {"fiveHour": {"usedPct": 10}, "sevenDay": {"usedPct": *self.0.lock().unwrap()}}}));
        }
        Err("not served".into())
    }
}

#[tokio::test]
async fn meter_limits_guard_warming_when_no_terminal_session_writes_the_file() {
    let mut env = common::env().await;
    let pool = std::sync::Arc::new(PoolMeter(std::sync::Mutex::new(95.5)));
    env.state.usage = std::sync::Arc::new(nier::services::stats::Meter::new(pool.clone()));
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (_, running) = warm_worker(&env, 120_000).await;
    let _ = std::fs::remove_file(&env.state.config.rate_limits_path);
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert!(!warming::guards_ok(&env.state, now));
    *pool.0.lock().unwrap() = 40.0;
    let later = now + 3 * MIN;
    set_idle(&running, 56 * MIN, later);
    assert_eq!(warming::tick(&env.state, later).await, 1);
}

#[tokio::test]
async fn missing_meter_limits_are_reported_once_the_cached_ones_are_too_old() {
    let env = common::env().await;
    let now = nier::db::now_ms();
    warming::refresh_limits(&env.state, now).await;
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 1);
}

#[tokio::test]
async fn the_guard_refuses_to_warm_without_fresh_limits() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    let _ = std::fs::remove_file(&env.state.config.rate_limits_path);
    assert!(!warming::guards_ok(&env.state, now), "no limits file");
    assert_eq!(warming::tick(&env.state, now).await, 0);
    std::fs::write(&env.state.config.rate_limits_path, "{not json").unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    fresh_limits(&env, now - 16 * MIN);
    assert_eq!(warming::tick(&env.state, now).await, 0, "limits older than 15 minutes");
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert!(rows.as_array().unwrap().is_empty());
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 1);
}

#[tokio::test]
async fn an_engine_without_warming_is_never_warmed() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 3).await;
    common::wait_for("the pi worker being registered", async || env.state.workers.get(t).is_some()).await;
    let running = env.state.workers.get(t).unwrap();
    for _ in 0..200 {
        let ready = {
            let s = running.status_for_tests();
            s.session_id.is_some() && !s.working
        };
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.status_for_tests().context_tokens = 120_000;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
}

/// What the status line of the worker posts: `used` of both plan windows, read with a model call `called_ago` before now.
async fn status_line(env: &common::Env, used: f64, called_ago: i64, ttl: Option<&str>) {
    let token = env.engine.spec("nier-1").unwrap().env.iter().find(|(k, _)| k == "NIER_WORKER_TOKEN").unwrap().1.clone();
    let called = (nier::db::now_ms() - called_ago) / 1000;
    let stdin = json!({
        "model": {"id": "claude-opus-5-5"},
        "context_window": {"context_window_size": 1000000, "used_percentage": 30},
        "prompt_cache": {"warm": true, "ttl": ttl, "expires_at": called + 3600},
        "rate_limits": {"five_hour": {"used_percentage": used}, "seven_day": {"used_percentage": used}},
    });
    let body = nier::cli::hook::status_meta(&stdin.to_string()).unwrap();
    let request = axum::http::Request::post("/internal/status").header("x-nier-worker", token).header("content-type", "application/json").body(axum::body::Body::from(body.to_string())).unwrap();
    let answer = tower::ServiceExt::oneshot(nier::internal::router(env.state.clone()), request).await.unwrap();
    assert_eq!(answer.status(), 200);
}

/// A week of Claude Code's own turns, enough for warm-ups to stay within their share.
async fn used_claude(env: &common::Env, thread: i64) {
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) SELECT ?1, COALESCE(MAX(seq), 0) + 1, ?2, 'usage', 'assistant', ?3, 1 FROM events WHERE thread_id = ?1")
        .bind(thread)
        .bind(nier::db::now_ms() - 24 * 60 * MIN)
        .bind(json!({"model": "claude-opus-5-5", "input": 1_000_000, "cache_write": 0, "cache_read": 0, "output": 100_000}).to_string())
        .execute(&env.state.pool)
        .await
        .unwrap();
    warming::refresh_limits(&env.state, nier::db::now_ms()).await;
}

async fn warm_up_of(env: &common::Env, thread: i64, input: i64, ago: i64) {
    let topic = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id;
    let row = nier::db::warmups::NewWarmup { thread_id: thread, topic_id: topic, session_id: "earlier", ts: nier::db::now_ms() - ago, ok: true, cache_read: 0, input, output: 0, reason: None };
    nier::db::warmups::insert(&env.state.pool, &row).await.unwrap();
    warming::refresh_limits(&env.state, nier::db::now_ms()).await;
}

async fn without_history() -> (common::Env, i64, std::sync::Arc<nier::services::workers::Running>) {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 300_000).await;
    (env, t, running)
}

async fn without_source() -> (common::Env, i64, std::sync::Arc<nier::services::workers::Running>) {
    let (env, t, running) = without_history().await;
    used_claude(&env, t).await;
    (env, t, running)
}

#[tokio::test]
async fn without_a_usage_source_the_limits_claude_code_reports_allow_two_hours_of_warming() {
    let (env, _, running) = without_source().await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert!(!warming::guards_ok(&env.state, now), "the limits file needs a source");
    assert_eq!(warming::tick(&env.state, now).await, 0);
    status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
    assert!(warming::guards_ok(&env.state, now));
    assert!(!warming::guards_ok(&env.state, now + 5 * MIN), "the reading is as old as its model call, not as its arrival");
    assert_eq!(warming::tick(&env.state, now).await, 1);
    let (last_activity, warm_until) = {
        let s = running.status_for_tests();
        (s.last_activity, s.meta.as_ref().and_then(|m| m.warm_until))
    };
    assert_eq!(warm_until, Some(last_activity + 120 * MIN));
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 0, "usage off on purpose is not a bug");
}

#[tokio::test]
async fn without_a_usage_source_a_large_conversation_is_summarized_after_two_hours() {
    let (env, _, running) = without_source().await;
    let now = nier::db::now_ms();
    set_idle(&running, 121 * MIN, now);
    {
        let mut s = running.status_for_tests();
        s.last_warm = now - 56 * MIN;
        s.warm_ok_at = now - 56 * MIN;
    }
    status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
    assert!(warming::guards_ok(&env.state, now));
    assert_eq!(warming::tick(&env.state, now).await, 0, "a source would keep this size for five hours");
    assert_eq!(swept(&env, now).await, 1);
}

#[tokio::test]
async fn without_a_usage_source_high_limits_or_an_unknown_cache_life_give_a_summary() {
    for (used, ttl) in [(85.0, Some("1h")), (20.0, None)] {
        let (env, t, running) = without_source().await;
        let now = nier::db::now_ms();
        set_idle(&running, 56 * MIN, now);
        status_line(&env, used, 56 * MIN, ttl).await;
        assert_eq!(warming::tick(&env.state, now).await, 0, "{used} {ttl:?}");
        assert_eq!(swept(&env, now).await, 1, "{used} {ttl:?}");
        assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
    }
}

#[tokio::test]
async fn the_plug_in_is_given_a_ceiling_only_without_a_usage_source() {
    for (sourced, ceiling) in [(true, None), (false, Some(80.0))] {
        let env = common::env_with(|c| {
            if !sourced {
                c.usage = nier::config::UsageConfig::None;
            }
        })
        .await;
        let asked = fake_mod_answering(env.state.config.warm_dir.clone(), json!({"ok": true}));
        let (t, running) = warm_worker(&env, 120_000).await;
        used_claude(&env, t).await;
        let now = nier::db::now_ms();
        set_idle(&running, 56 * MIN, now);
        fresh_limits(&env, now);
        status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
        assert_eq!(warming::tick(&env.state, now).await, 1);
        assert_eq!(asked.lock().unwrap()[0]["max_used"].as_f64(), ceiling);
    }
}

#[tokio::test]
async fn a_cache_someone_else_just_warmed_counts_as_warm_and_is_not_recorded() {
    let env = common::env().await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    fake_mod_answering(env.state.config.warm_dir.clone(), json!({"ok": false, "reason": "already warm", "expires_at": now + 40 * MIN}));
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    {
        let s = running.status_for_tests();
        assert_eq!((s.warm_ok_at, s.warm_failed), (now - 20 * MIN, false));
    }
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert!(rows.as_array().unwrap().is_empty());
    assert_eq!(swept(&env, now).await, 0);
}

#[tokio::test]
async fn without_a_usage_source_a_new_install_earns_its_warm_ups() {
    let (env, t, running) = without_history().await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
    sqlx::query("DELETE FROM events WHERE kind = 'usage'").execute(&env.state.pool).await.unwrap();
    warming::refresh_limits(&env.state, now).await;
    assert!(!warming::guards_ok(&env.state, now), "nothing used yet, nothing to take a share of");
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert!(!running.status_for_tests().meta.as_ref().unwrap().warm_unknown, "the limits are known");
    used_claude(&env, t).await;
    assert!(warming::guards_ok(&env.state, now));
}

#[tokio::test]
async fn without_a_usage_source_warm_ups_stop_at_two_percent_of_what_claude_code_used() {
    let (env, t, running) = without_source().await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
    warm_up_of(&env, t, 40_000, 8 * 24 * 60 * MIN).await;
    assert!(warming::guards_ok(&env.state, now), "a warm-up older than 7 days no longer counts");
    warm_up_of(&env, t, 40_000, 60 * MIN).await;
    assert!(!warming::guards_ok(&env.state, now), "40000 is over 2% of the 1565000 used");
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert_eq!(swept(&env, now).await, 1);
    assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
}

#[tokio::test]
async fn unticking_keep_conversations_warm_summarizes_before_the_cache_expires() {
    for sourced in [true, false] {
        let env = common::env_with(|c| {
            if !sourced {
                c.usage = nier::config::UsageConfig::None;
            }
        })
        .await;
        fake_mod(env.state.config.warm_dir.clone(), true);
        let (t, running) = warm_worker(&env, 300_000).await;
        used_claude(&env, t).await;
        let now = nier::db::now_ms();
        set_idle(&running, 56 * MIN, now);
        fresh_limits(&env, now);
        status_line(&env, 20.0, 56 * MIN, Some("1h")).await;
        env.call("PUT", "/api/options/warming", Some(json!({"ticked": false}))).await;
        assert_eq!(warming::tick(&env.state, now).await, 0, "{sourced}");
        {
            let s = running.status_for_tests();
            let meta = s.meta.as_ref().unwrap();
            assert_eq!((meta.warm_until, meta.warm_unknown), (meta.cache_until, false), "{sourced}");
        }
        assert_eq!(swept(&env, now).await, 1, "{sourced}");
    }
}

#[tokio::test]
async fn unknown_limits_are_said_on_the_cache_line() {
    let (env, _, running) = without_source().await;
    status_line(&env, 20.0, 61 * MIN, Some("1h")).await;
    assert!(running.status_for_tests().meta.as_ref().unwrap().warm_unknown, "a reading over an hour old");
    status_line(&env, 20.0, MIN, Some("1h")).await;
    assert!(!running.status_for_tests().meta.as_ref().unwrap().warm_unknown);
    status_line(&env, 85.0, 0, Some("1h")).await;
    assert!(!running.status_for_tests().meta.as_ref().unwrap().warm_unknown, "high is not unknown");
}

/// The database as a Nier stopped `ago` after the thread's last model call left it, and Nier started again on it.
async fn restarted(env: &common::Env, thread: i64, ago: i64) -> nier::AppState {
    let called = nier::db::now_ms() - ago;
    sqlx::query("UPDATE events SET ts = ? WHERE thread_id = ? AND kind = 'usage'").bind(called).bind(thread).execute(&env.state.pool).await.unwrap();
    sqlx::query("UPDATE workers SET last_activity = ? WHERE thread_id = ?").bind(called).bind(thread).execute(&env.state.pool).await.unwrap();
    env.engine.set_context("nier-1", "claude-opus-5-5", 120_000);
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    fresh
}

#[tokio::test]
async fn a_restart_keeps_the_time_of_the_last_model_call() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, _) = warm_worker(&env, 120_000).await;
    let fresh = restarted(&env, t, 50 * MIN).await;
    let now = nier::db::now_ms();
    fresh_limits(&env, now + 6 * MIN);
    assert_eq!(warming::tick(&fresh, now + 6 * MIN).await, 1, "56 minutes after the call, not after the restart");
}

#[tokio::test]
async fn a_restart_never_warms_a_cache_that_went_cold() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, _) = warm_worker(&env, 120_000).await;
    let fresh = restarted(&env, t, 50 * MIN).await;
    let now = nier::db::now_ms();
    fresh_limits(&env, now + 56 * MIN);
    assert_eq!(warming::tick(&fresh, now + 56 * MIN).await, 0, "the cache went cold 46 minutes ago");
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert!(rows.as_array().unwrap().is_empty(), "nothing was asked of the cold session");
}

#[tokio::test]
async fn a_restart_keeps_the_time_of_the_last_warm_up() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, _) = warm_worker(&env, 120_000).await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let row = nier::db::warmups::NewWarmup { thread_id: t, topic_id: topic, session_id: "session-nier-1", ts: nier::db::now_ms() - 10 * MIN, ok: true, cache_read: 0, input: 1, output: 0, reason: None };
    nier::db::warmups::insert(&env.state.pool, &row).await.unwrap();
    let fresh = restarted(&env, t, 70 * MIN).await;
    let now = nier::db::now_ms();
    fresh_limits(&env, now + 46 * MIN);
    assert_eq!(warming::tick(&fresh, now + 46 * MIN).await, 1, "56 minutes after the warm-up");
}

#[tokio::test]
async fn a_restart_keeps_the_time_the_summary_is_due() {
    let env = common::env().await;
    let (t, _) = warm_worker(&env, 120_000).await;
    let fresh = restarted(&env, t, 50 * MIN).await;
    let now = nier::db::now_ms();
    assert_eq!(workers::sweep_once(&fresh, now + 6 * MIN).await.swapped, 1, "the cache goes cold 10 minutes after the restart");
    assert_eq!(marker(&env, t).await["text"], "Restarted from a summary");
}

async fn pi_worker(env: &common::Env) -> (i64, std::sync::Arc<nier::services::workers::Running>) {
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 3).await;
    env.idle(t).await;
    (t, env.state.workers.get(t).unwrap())
}

#[tokio::test]
async fn an_engine_that_gave_no_cache_lifetime_never_loses_its_summary_to_one() {
    let env = common::env().await;
    let (t, running) = pi_worker(&env).await;
    let now = nier::db::now_ms();
    set_idle(&running, 5 * 60 * MIN, now);
    assert_eq!(swept(&env, now).await, 1);
    let body = env.events(t).await.into_iter().rev().find(|e| e["kind"] == "marker").unwrap()["body"].clone();
    assert_eq!((body["text"].as_str(), body["cold"].as_bool()), (Some("Restarted from a summary"), None));
}

#[tokio::test]
async fn pi_shows_no_context_figure_it_did_not_give() {
    let env = common::env().await;
    let (_, running) = pi_worker(&env).await;
    let meta = nier::services::live::meta_of(&env.state, &running).await;
    assert_eq!((meta.ctx_used, meta.ctx_pct), (0, None), "the token totals of a turn are not pi's context figure");
}

#[tokio::test]
async fn the_week_of_tokens_is_summed_only_when_a_conversation_can_be_warmed() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let summed = || env.state.accounts.warm_within_share.load(std::sync::atomic::Ordering::Relaxed);
    let idle_topic = env.new_thread("idle").await;
    used_claude(&env, idle_topic).await;
    assert!(!summed(), "no conversation is running");
    let (_, _running) = warm_worker(&env, 300_000).await;
    env.call("PUT", "/api/options/warming", Some(json!({"ticked": false}))).await;
    warming::refresh_limits(&env.state, nier::db::now_ms()).await;
    assert!(!summed(), "warming is off");
    env.call("PUT", "/api/options/warming", Some(json!({"ticked": true}))).await;
    warming::refresh_limits(&env.state, nier::db::now_ms()).await;
    assert!(summed());
}
