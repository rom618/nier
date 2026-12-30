mod common;
use async_trait::async_trait;
use nier::services::stats::Meter;
use nier::services::usage::JsonApi;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct FakeSource {
    calls: Mutex<Vec<String>>,
    fail: bool,
    points: f64,
    requests: i64,
    split: bool,
}

#[async_trait]
impl JsonApi for FakeSource {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(path.to_string());
        if self.fail {
            return Err("the source answered 500".into());
        }
        if path == "/api/statusline" {
            return Ok(json!({"pool": {"accounts": [
                {"name": "Account A", "fiveHour": {"usedPct": 40.04, "resetAt": "2026-11-30T11:20:00.000Z"}, "sevenDay": {"usedPct": 97, "resetAt": "2026-11-30T22:00:00.000Z"}},
                {"name": "Account B"}
            ]}}));
        }
        if path.starts_with("/api/agent/usage/totals?account=Account%20A&") {
            return Ok(json!({"accounts": [{"account": "Account A", "outsideMeter": {"points": 4.0}}]}));
        }
        if path.starts_with("/api/agent/ledger") {
            return Ok(json!({"accounts": [
                {"account": "Account A", "billing": {"priceEur": 12.0}, "month": {"key": "2026-11-01", "start": 0, "end": 4_000_000_000_000_i64, "days": 30, "capacityPoints": 400.0, "usedPoints": 200.0, "outsidePoints": 1.5, "bonusPoints": 100.0, "unusedPoints": 2.0}, "runningWindow": {"usedPct": 80, "resetAt": 4_000_000_000_000_i64}},
                {"account": "Account B", "billing": {"priceEur": 12.0}, "month": {"key": "2026-11-01", "days": 30, "capacityPoints": 400.0, "usedPoints": 10.0, "outsidePoints": 0, "bonusPoints": 0, "unusedPoints": 0, "end": 4_000_000_000_000_i64}, "runningWindow": {"usedPct": 5, "resetAt": 4_000_000_000_000_i64}}
            ]}));
        }
        if self.split {
            return Ok(json!({"sessions": [
                {"sessionId": "session-nier-1", "points": 10.0, "requests": 9, "accounts": ["Account A", "Account B"], "byModel": {"opus": {"points": 10.0}}, "byAccount": [
                    {"account": "Account A", "points": 3.0, "byModel": {"opus": {"points": 3.0}}},
                    {"account": "Account B", "points": 7.0, "byModel": {"opus": {"points": 7.0}}}
                ]}
            ]}));
        }
        Ok(json!({"sessions": [
            {"sessionId": "session-nier-1", "points": self.points, "requests": self.requests, "accounts": ["Account A"], "byModel": {"opus": {"points": 0}, "sonnet": {"points": 4.0}, "haiku": {"points": 6.0}, "other": {"points": 0}}},
            {"sessionId": "unknown-zero", "points": 0, "accounts": [], "byModel": {}}
        ]}))
    }
}

#[tokio::test]
async fn usage_and_stats_group_meter_points_by_topic_with_warmup_share() {
    let mut env = common::env().await;
    let fake = Arc::new(FakeSource { calls: Mutex::new(Vec::new()), fail: false, points: 10.0, requests: 5, split: false });
    env.state.usage = Arc::new(Meter::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    for _ in 0..100 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'usage'").fetch_one(&env.state.pool).await.unwrap();
        if n >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, ?, 'session-nier-1', 1, 1, 120000, 5, 4)").bind(thread).bind(t["id"].as_i64().unwrap()).execute(&env.state.pool).await.unwrap();

    let (s, usage) = env.call("GET", "/api/usage", None).await;
    assert_eq!((s.as_u16(), usage["engines"].as_array().map(Vec::len)), (200, Some(1)), "{usage}");
    let engine = &usage["engines"][0];
    assert_eq!((engine["key"].as_str(), engine["from"].as_str(), engine["left_pct"].as_f64(), engine["status"].as_str()), (Some("claude"), Some("proxy"), Some(95.0), Some("amber")), "{engine}");
    assert_eq!(engine["why"].as_str(), Some("Account A not read since its limits reset: not counted"));
    let usage = &engine["accounts"];
    assert_eq!(usage[0]["name"], "Account A");
    let labels: Vec<_> = usage[0]["windows"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(labels, ["5h", "7d", "month"]);
    assert_eq!(usage[0]["windows"][2]["used_pct"], 50.0);
    assert_eq!(usage[0]["windows"][0]["used_pct"], 40.0);
    assert_eq!(usage[0]["windows"][1]["used_pct"], 97.0);
    assert_eq!(usage[1]["windows"][0]["resets_at"].as_i64(), Some(4_000_000_000_000));
    let second: Vec<_> = usage[1]["windows"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(second, ["7d", "month"]);
    assert_eq!(usage[1]["windows"][0]["used_pct"], 5.0);

    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!((s.as_u16(), stats["model"].as_str()), (200, Some("stats")));
    assert_eq!((stats["page"]["group_label"].as_str(), stats["page"]["pending"].as_bool(), stats["page"]["groups"].as_array().unwrap().len()), (Some("Engine family"), Some(false), 1));
    let claude = &stats["page"]["groups"][0];
    let rate = 12.0 / (100.0 * 30.0 / 7.0);
    let num = |v: &Value| v.as_f64().unwrap();
    assert_eq!((claude["key"].as_str(), claude["label"].as_str(), claude["currency"].as_str()), (Some("claude"), Some("Claude"), Some("EUR")));
    assert!(["week_pct", "week_eur", "today_pct", "today_eur", "shared"].iter().all(|k| claude[*k].is_null()), "the limits of the accounts are never added: {claude}");
    let first = &claude["accounts"][0];
    assert_eq!((first["label"].as_str(), num(&first["week_pct"]), num(&first["week_eur"]), first["week_resets_ms"].as_i64()), (Some("Account A"), 80.0, 80.0 * rate, Some(4_000_000_000_000)));
    let plan = &first["plan"];
    let capacity = 100.0 * 30.0 / 7.0;
    assert_eq!((plan["month_label"].as_str(), plan["month_end_ms"].as_i64(), num(&plan["month_used"]), num(&plan["price_eur"])), (Some("2026-11-01"), Some(4_000_000_000_000), 200.0, 12.0));
    assert_eq!((num(&plan["capacity"]), num(&plan["bonus"]), num(&plan["unused"]), num(&plan["rate"])), (capacity, 100.0, 2.0, rate));
    assert_eq!((num(&plan["used"]), num(&plan["used_eur"]), num(&plan["net_eur"])), (capacity + 98.0, (capacity + 98.0) * rate, 98.0 * rate));
    assert_eq!(claude["topics"].as_array().unwrap().len(), 1);
    let row = &claude["topics"][0];
    assert_eq!((row["name"].as_str(), num(&row["pct"]), num(&row["eur"]), row["conversations"].is_null()), (Some("job"), 10.0, 10.0 * rate, true));
    assert_eq!(row["models"], json!([{"model": "sonnet", "pct": 4.0, "eur": 4.0 * rate}, {"model": "haiku", "pct": 6.0, "eur": 6.0 * rate}]));
    let outside: Vec<_> = claude["outside"].as_array().unwrap().iter().map(|o| (o["label"].as_str().unwrap(), num(&o["pct"]))).collect();
    assert_eq!(outside, [("Claude Code outside Nier", 66.0 + 5.0), ("Not Claude Code", 4.0)], "computed per account, then added");
    assert_eq!(num(&claude["total_pct"]), 85.0);
    let warm = num(&claude["warm_pct"]);
    assert!(warm > 9.8 && warm < 9.9, "{warm}");
    assert!((num(&row["warm_eur"]) - warm * rate).abs() < 1e-12 && (num(&claude["warm_eur"]) - warm * rate).abs() < 1e-12);
    let calls = fake.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.starts_with("/api/agent/usage/sessions?ids=session-nier-1&from=")));
}

struct WithoutOutsideFigure(FakeSource);

#[async_trait]
impl JsonApi for WithoutOutsideFigure {
    async fn get(&self, path: &str) -> Result<Value, String> {
        let mut body = self.0.get(path).await?;
        if path.starts_with("/api/agent/usage/totals") {
            for account in body.get_mut("accounts").and_then(Value::as_array_mut).into_iter().flatten() {
                account.as_object_mut().unwrap().remove("outsideMeter");
            }
        }
        Ok(body)
    }
}

#[tokio::test]
async fn an_account_without_the_outside_figure_shows_the_split_as_unknown_not_zero() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(WithoutOutsideFigure(FakeSource { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 0, split: false }))));
    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200);
    let claude = &stats["page"]["groups"][0];
    let outside = claude["outside"].as_array().unwrap();
    assert_eq!(outside.len(), 2);
    assert!(outside.iter().all(|o| o["pct"].is_null() && o["eur"].is_null()), "{outside:?}");
    assert_eq!(claude["total_pct"].as_f64(), Some(85.0), "the total does not depend on the split");
}

#[tokio::test]
async fn a_source_failure_is_an_error_not_an_empty_answer() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(FakeSource { calls: Mutex::new(Vec::new()), fail: true, points: 0.0, requests: 0, split: false })));
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 500);
    assert!(v["error"].as_str().unwrap().contains("meter"));
}

#[tokio::test]
async fn a_topic_whose_calls_have_no_points_attributed_yet_is_listed_with_zero() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(FakeSource { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 4, split: false })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "fresh", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200);
    let topics = stats["page"]["groups"][0]["topics"].as_array().unwrap();
    assert_eq!(topics.len(), 1, "{stats}");
    assert_eq!((topics[0]["name"].as_str(), topics[0]["pct"].as_f64()), (Some("fresh"), Some(0.0)));

    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(FakeSource { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 0, split: false })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "silent", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (_, stats) = env.call("GET", "/api/stats", None).await;
    assert!(stats["page"]["groups"][0]["topics"].as_array().unwrap().is_empty());
}

struct RouteSource {
    calls: Mutex<Vec<String>>,
    route: Mutex<Option<Value>>,
}

#[async_trait]
impl JsonApi for RouteSource {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(path.to_string());
        if path.starts_with("/api/agent/usage/route") {
            return match self.route.lock().unwrap().clone() {
                Some(v) => Ok(v),
                None => Err("the source answered 404".into()),
            };
        }
        let from: i64 = path.rsplit("from=").next().unwrap().parse().unwrap();
        let accounts = if from < chrono_now() - 3_600_000 * 24 { json!(["Account A", "Account B"]) } else { json!(["Account B"]) };
        Ok(json!({"sessions": [{"sessionId": "session-nier-1", "points": 1.0, "requests": 4, "lastAt": chrono_now() - 5000, "accounts": accounts}]}))
    }
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

#[tokio::test]
async fn thread_accounts_name_the_account_of_the_latest_request_and_are_cached() {
    let mut env = common::env().await;
    let fake = Arc::new(RouteSource { calls: Mutex::new(Vec::new()), route: Mutex::new(None) });
    env.state.usage = Arc::new(Meter::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list[0]["thread_id"], thread);
    assert_eq!(list[0]["account"], "Account B");
    let calls = fake.calls.lock().unwrap().len();
    assert_eq!(calls, 3);
    env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(fake.calls.lock().unwrap().len(), calls);
}

#[tokio::test]
async fn thread_accounts_carry_the_next_account_and_reason_and_survive_a_route_failure() {
    let mut env = common::env().await;
    let fake = Arc::new(RouteSource { calls: Mutex::new(Vec::new()), route: Mutex::new(None) });
    env.state.usage = Arc::new(Meter::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list[0]["account"], "Account B");
    assert!(list[0]["next"].is_null() && list[0]["reason"].is_null());

    *fake.route.lock().unwrap() = Some(json!({"now": 1, "sessions": [
        {"session": "session-nier-1", "current": "Account B", "lastRequestAt": 5, "sticky": false, "next": "Account A", "reason": "current_limited", "stickyUntil": null}
    ]}));
    env.state.accounts.expire_routes();
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!((list[0]["account"].as_str(), list[0]["next"].as_str(), list[0]["reason"].as_str()), (Some("Account B"), Some("Account A"), Some("current_limited")));
    let route_calls: Vec<String> = fake.calls.lock().unwrap().iter().filter(|c| c.starts_with("/api/agent/usage/route")).cloned().collect();
    assert_eq!(route_calls.last().unwrap(), "/api/agent/usage/route?sessions=session-nier-1");
}

#[tokio::test]
async fn a_session_that_moved_accounts_counts_its_points_on_each_account() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(FakeSource { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 0, split: true })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "moved", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (_, stats) = env.call("GET", "/api/stats", None).await;
    let claude = &stats["page"]["groups"][0];
    assert_eq!(claude["topics"][0]["pct"].as_f64(), Some(3.0 + 7.0), "{claude}");
    assert_eq!(claude["outside"][0]["pct"].as_f64(), Some(73.0), "77 outside on the first account, 4 of them not through the shared pool, none on the second");
}

async fn record(env: &common::Env, thread: i64, seq: i64, ts: i64, session: &str, model: &str, [input, cache_write, cache_read, output]: [i64; 4]) {
    let body = json!({"model": model, "input": input, "cache_write": cache_write, "cache_read": cache_read, "output": output, "message_id": format!("m{seq}"), "session_id": session});
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (?, ?, ?, 'usage', 'assistant', ?, 1)").bind(thread).bind(seq).bind(ts).bind(body.to_string()).execute(&env.state.pool).await.unwrap();
}

#[tokio::test]
async fn without_a_usage_source_stats_and_cost_count_the_tokens_of_nier_itself() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let garden = env.new_thread("garden").await;
    let atlas = env.new_thread("atlas").await;
    for (path, empty) in [("/api/usage", json!({"engines": []})), ("/api/accounts/threads", json!([]))] {
        let (s, v) = env.call("GET", path, None).await;
        assert_eq!((s.as_u16(), v), (200, empty), "{path}");
    }
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"model": "stats", "page": {"group_label": "Engine", "pending": false, "groups": []}})));

    let midnights = nier::db::item_wake::local_midnights(&env.state.pool, nier::db::now_ms(), 7).await.unwrap();
    let (today, day) = (midnights[6], 86_400_000);
    sqlx::query("INSERT INTO workers (thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (?, 'codex', 'session-codex', 'x', 'x', 'dead', 0, 0)").bind(atlas).execute(&env.state.pool).await.unwrap();
    record(&env, garden, 101, today, "session-garden", "claude-opus-5-5", [100, 200, 5000, 30]).await;
    record(&env, garden, 102, today - 1, "session-garden", "claude-sonnet-5-6", [10, 20, 70, 3]).await;
    record(&env, garden, 103, today - 10 * day, "session-garden", "claude-opus-5-5", [1000, 0, 9, 0]).await;
    record(&env, garden, 104, today - 40 * day, "session-garden", "claude-opus-5-5", [777_000, 0, 0, 0]).await;
    record(&env, atlas, 101, today, "session-codex", "gpt-6-astra", [50, 0, 400, 5]).await;

    let (_, v) = env.call("GET", "/api/stats", None).await;
    let groups = v["page"]["groups"].as_array().unwrap();
    let said: Vec<_> = groups.iter().map(|g| (g["key"].as_str().unwrap(), g["tokens"].as_i64().unwrap(), g["cache_read_tokens"].as_i64().unwrap())).collect();
    assert_eq!(said, [("claude", 363, 5070), ("codex", 55, 400)], "the engine that ran the session, else the thread's: {v}");
    let claude = &groups[0];
    let days: Vec<_> = claude["days"].as_array().unwrap().iter().map(|d| (d["ts"].as_i64().unwrap(), d["tokens"].as_i64().unwrap())).collect();
    assert_eq!(days[5..], [(midnights[5], 33), (today, 330)], "days are cut at local midnight");
    assert_eq!((days.len(), days[..5].iter().map(|d| d.1).sum::<i64>()), (7, 0));
    assert_eq!((claude["topics"][0]["name"].as_str(), claude["topics"][0]["models"][0]["model"].as_str(), claude["topics"][0]["models"][1]["tokens"].as_i64()), (Some("garden"), Some("opus"), Some(33)));
    assert!(["week_pct", "week_eur", "total_pct", "total_eur", "currency", "shared"].iter().all(|k| claude[*k].is_null()), "{claude}");

    let (s, v) = env.call("POST", &format!("/api/threads/{garden}/command"), Some(json!({"name": "cost"}))).await;
    assert_eq!((s.as_u16(), v["note"].as_str()), (200, Some("This topic used 1.4k new tokens over the last 35 days (Opus 1.3k, Sonnet 33), and re-read 5.1k from the cache. No price is shown.")), "{v}");
}

#[tokio::test]
async fn a_sub_agent_of_a_nier_conversation_adds_to_its_topic_day_and_model() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let thread = env.new_thread("garden").await;
    let now = nier::db::now_ms();
    record(&env, thread, 1, now, "session-garden", "claude-opus-5-5", [100, 0, 0, 0]).await;
    for (id, agent, origin) in [(1, "a1", "nier"), (2, "a2", "terminal")] {
        sqlx::query("INSERT INTO transcripts (id, engine, session_id, agent_id, path, origin, state, topic_id, thread_id, started, scanned) VALUES (?, 'claude-code', 'session-garden', ?, '', ?, 'linked', (SELECT topic_id FROM threads WHERE id = ?), ?, ?, ?)")
            .bind(id).bind(agent).bind(origin).bind(thread).bind(thread).bind(now).bind(now).execute(&env.state.pool).await.unwrap();
        sqlx::query("INSERT INTO file_usage (transcript_id, slot, model, input, cache_write, cache_read, output) VALUES (?, ?, 'claude-sonnet-5-6', 40, 1, 7, 2)").bind(id).bind(now - now % 600_000).execute(&env.state.pool).await.unwrap();
    }
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    let claude = &v["page"]["groups"][0];
    assert_eq!((claude["tokens"].as_i64(), claude["cache_read_tokens"].as_i64(), claude["days"][6]["tokens"].as_i64()), (Some(143), Some(7), Some(143)), "a terminal session is left out: {claude}");
    assert_eq!(claude["topics"][0]["models"][1]["tokens"].as_i64(), Some(43));
}

#[tokio::test]
async fn the_token_query_reads_the_usage_records_by_their_index() {
    let env = common::env().await;
    let sql = sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {}", nier::db::warmups::TOKENS_BY_DAY));
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(sql).bind(0_i64).bind(None::<i64>).bind(0_i64).bind(0_i64).fetch_all(&env.state.pool).await.unwrap();
    let plan: Vec<String> = plan.into_iter().map(|row| row.3).collect();
    for index in ["SEARCH e USING INDEX events_usage", "SEARCH f USING INDEX file_usage_slot"] {
        assert!(plan.iter().any(|line| line.starts_with(index)), "{plan:?}");
    }
}

const MIDNIGHT_SINCE: [f64; 7] = [20.0, 18.0, 15.0, 9.0, 9.5, 4.0, 1.0];

struct DaySource {
    calls: Mutex<Vec<String>>,
    midnights: Vec<i64>,
    broken: Mutex<bool>,
    running: std::sync::atomic::AtomicUsize,
    peak: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl JsonApi for DaySource {
    async fn get(&self, path: &str) -> Result<Value, String> {
        use std::sync::atomic::Ordering::SeqCst;
        self.calls.lock().unwrap().push(path.to_string());
        if path.starts_with("/api/agent/ledger") {
            return Ok(json!({"accounts": [{"account": "Account A", "billing": {"priceEur": 30.0}, "month": {"days": 7}, "runningWindow": {"usedPct": 50, "resetAt": 4_000_000_000_000_i64}}]}));
        }
        if !path.starts_with("/api/agent/usage/sessions?") {
            return Err("not served".into());
        }
        let from: i64 = path.rsplit("from=").next().unwrap().parse().unwrap();
        let points = match self.midnights.iter().position(|m| *m == from) {
            None => 20.0,
            Some(i) => {
                if *self.broken.lock().unwrap() && i == 3 {
                    return Err("the source answered 500".into());
                }
                let now = self.running.fetch_add(1, SeqCst) + 1;
                self.peak.fetch_max(now, SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                self.running.fetch_sub(1, SeqCst);
                MIDNIGHT_SINCE[i]
            }
        };
        Ok(json!({"sessions": [{"sessionId": "session-nier-1", "points": points, "requests": 2, "accounts": ["Account A"], "byAccount": [{"account": "Account A", "points": points}]}]}))
    }
}

async fn day_env() -> (common::Env, Arc<DaySource>, i64) {
    let mut env = common::env().await;
    let now = nier::db::now_ms();
    let midnights = nier::db::item_wake::local_midnights(&env.state.pool, now, 7).await.unwrap();
    let fake = Arc::new(DaySource { calls: Mutex::new(Vec::new()), midnights, broken: Mutex::new(false), running: 0.into(), peak: 0.into() });
    env.state.usage = Arc::new(Meter::new(fake.clone()));
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    (env, fake, now)
}

fn day_calls(fake: &DaySource, from: usize) -> Vec<i64> {
    let calls = fake.calls.lock().unwrap()[from..].to_vec();
    let mut froms: Vec<i64> = calls.iter().filter(|c| c.starts_with("/api/agent/usage/sessions?")).map(|c| c.rsplit("from=").next().unwrap().parse().unwrap()).filter(|f| fake.midnights.contains(f)).collect();
    froms.sort();
    froms
}

#[tokio::test]
async fn an_account_day_is_the_usage_since_its_midnight_minus_the_next_one_never_below_zero() {
    let (env, fake, now) = day_env().await;
    assert_eq!(fake.midnights.len(), 7);
    assert!(fake.midnights.windows(2).all(|w| (23..=25).contains(&((w[1] - w[0]) / 3_600_000))) && (0..25 * 3_600_000).contains(&(now - fake.midnights[6])), "{:?}", fake.midnights);
    let page = serde_json::to_value(env.state.usage.stats(&env.state, now).await.unwrap()).unwrap();
    let days = page["page"]["groups"][0]["days"].as_array().unwrap().clone();
    assert_eq!(days.iter().map(|d| d["ts"].as_i64().unwrap()).collect::<Vec<_>>(), fake.midnights);
    assert!(days.iter().all(|d| d["pct"].is_null() && d["eur"].is_null()), "the source gives no account total for a day");
    let points: Vec<f64> = days.iter().map(|d| d["topics"].get(0).map_or(0.0, |t| t["pct"].as_f64().unwrap())).collect();
    assert_eq!(points, [2.0, 3.0, 6.0, 0.0, 5.5, 3.0, 1.0]);
    assert_eq!((days[0]["topics"][0]["name"].as_str(), days[0]["topics"][0]["eur"].as_f64()), (Some("job"), Some(2.0 * 30.0 / 100.0)));
    assert!(days[3]["topics"].as_array().unwrap().is_empty());
    assert_eq!(day_calls(&fake, 0), fake.midnights);
    assert!(fake.peak.load(std::sync::atomic::Ordering::SeqCst) <= 4);

    let before = fake.calls.lock().unwrap().len();
    env.state.usage.stats(&env.state, now + 30_000).await.unwrap();
    assert!(day_calls(&fake, before).is_empty(), "every day is cached");
    env.state.usage.stats(&env.state, now + 61_000).await.unwrap();
    assert_eq!(day_calls(&fake, before), fake.midnights[6..], "today is read again after a minute, past days are not");
}

#[tokio::test]
async fn one_failing_day_call_drops_the_day_table_and_keeps_the_rest_of_the_page() {
    let (env, fake, now) = day_env().await;
    *fake.broken.lock().unwrap() = true;
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    let claude = &v["page"]["groups"][0];
    assert!(claude["days"].as_array().unwrap().is_empty());
    assert_eq!((claude["topics"][0]["name"].as_str(), claude["topics"][0]["pct"].as_f64()), (Some("job"), Some(20.0)));
    *fake.broken.lock().unwrap() = false;
    let page = serde_json::to_value(env.state.usage.stats(&env.state, now).await.unwrap()).unwrap();
    assert_eq!(page["page"]["groups"][0]["days"].as_array().unwrap().len(), 7);
}

struct ManyAccounts {
    count: usize,
}

#[async_trait]
impl JsonApi for ManyAccounts {
    async fn get(&self, path: &str) -> Result<Value, String> {
        if path.starts_with("/api/agent/ledger") {
            let accounts: Vec<Value> = (0..self.count).map(|i| json!({"account": format!("Account {i}"), "billing": {"priceEur": 30.0}, "month": {"days": 7, "usedPoints": 20.0, "bonusPoints": 0, "unusedPoints": 0}, "runningWindow": {"usedPct": 10 * (i + 1), "resetAt": 4_000_000_000_000_i64}})).collect();
            return Ok(json!({"accounts": accounts}));
        }
        if !path.starts_with("/api/agent/usage/sessions?") {
            return Ok(json!({"accounts": []}));
        }
        let by_account: Vec<Value> = (0..self.count.max(1)).map(|i| json!({"account": format!("Account {i}"), "points": 2.0})).collect();
        Ok(json!({"sessions": [{"sessionId": "session-nier-1", "points": 2.0 * self.count.max(1) as f64, "requests": 2, "byAccount": by_account}]}))
    }
}

async fn page_with(count: usize) -> Value {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(ManyAccounts { count })));
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    v["page"]["groups"][0].clone()
}

#[tokio::test]
async fn an_engine_tab_holds_no_one_two_or_six_accounts() {
    for count in [0, 1, 2, 6] {
        let g = page_with(count).await;
        assert_eq!((g["key"].as_str(), g["accounts"].as_array().unwrap().len()), (Some("claude"), count), "{g}");
        assert!(g["week_pct"].is_null() && g["week_eur"].is_null(), "no added limit: {g}");
        let shares: Vec<_> = g["accounts"].as_array().unwrap().iter().map(|a| a["week_pct"].as_f64().unwrap()).collect();
        assert_eq!(shares, (0..count).map(|i| 10.0 * (i + 1) as f64).collect::<Vec<_>>(), "one limit per account");
        let points = 2.0 * count.max(1) as f64;
        assert_eq!((g["topics"][0]["name"].as_str(), g["topics"][0]["pct"].as_f64()), (Some("job"), Some(points)), "one topics table for the engine: {g}");
        let days = g["days"].as_array().unwrap();
        assert_eq!((days.len(), days[6]["topics"][0]["pct"].as_f64()), (7, Some(points)), "{g}");
        if count == 0 {
            assert!(g["topics"][0]["eur"].is_null() && days[6]["topics"][0]["eur"].is_null() && g["total_eur"].is_null() && g["topics"][0]["warm_eur"].is_null(), "no price, no euros: {g}");
            assert!(g["outside"].as_array().unwrap().is_empty(), "nothing is known outside Nier: {g}");
            assert_eq!(g["total_pct"].as_f64(), Some(2.0));
        } else {
            assert!((g["topics"][0]["eur"].as_f64().unwrap() - points * 0.3).abs() < 1e-9, "{g}");
            assert_eq!(g["outside"].as_array().unwrap().len(), 2);
        }
    }
}

/// The answers of a meter, as given: the month ledger, the live status line and the account settings (None: refused).
struct MeterAnswers {
    ledger: Value,
    statusline: Value,
    settings: Arc<Mutex<Option<Value>>>,
}

#[async_trait]
impl JsonApi for MeterAnswers {
    async fn get(&self, path: &str) -> Result<Value, String> {
        if path == "/api/statusline" {
            return Ok(self.statusline.clone());
        }
        if path.starts_with("/api/agent/ledger") {
            return Ok(self.ledger.clone());
        }
        if path == "/api/agent/accounts" {
            return self.settings.lock().unwrap().clone().ok_or_else(|| "the source answered 403".into());
        }
        Ok(json!({"sessions": [], "accounts": []}))
    }
}

async fn meter_env(ledger: Value, statusline: Value) -> common::Env {
    meter_env_with(ledger, statusline, None).await
}

async fn meter_env_with(ledger: Value, statusline: Value, settings: Option<Value>) -> common::Env {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(MeterAnswers { ledger, statusline, settings: Arc::new(Mutex::new(settings)) })));
    env
}

fn ledger_of(names: &[&str]) -> Value {
    let account = |name: &&str| json!({"account": name, "month": {"capacityPoints": 400.0, "usedPoints": 40.0, "end": 4_000_000_000_000_i64}, "runningWindow": {"usedPct": 20, "resetAt": 4_000_000_000_000_i64}});
    json!({"accounts": names.iter().map(account).collect::<Vec<_>>()})
}

fn live(name: &str, five: f64, week: f64) -> Value {
    json!({"name": name, "fiveHour": {"usedPct": five, "resetAt": "2096-11-30T11:20:00.000Z"}, "sevenDay": {"usedPct": week, "resetAt": "2096-12-02T22:00:00.000Z"}})
}

#[tokio::test]
async fn the_accounts_are_those_of_both_answers_and_one_that_cannot_serve_is_shown_and_not_counted() {
    let env = meter_env(ledger_of(&["Nova", "Vega"]), json!({"pool": {"live": 2, "total": 3, "accounts": [live("Nova", 10.0, 40.0), live("Lyra", 100.0, 30.0)]}})).await;
    let (s, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!(s.as_u16(), 200, "{v}");
    let engine = &v["engines"][0];
    let shown: Vec<_> = engine["accounts"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap(), a["state"]["kind"].as_str().unwrap(), a["windows"].as_array().unwrap().len())).collect();
    assert_eq!(shown, [("Nova", "read", 3), ("Vega", "not_serving", 0), ("Lyra", "read", 2)], "{engine}");
    let out: Vec<_> = engine["out"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap(), a["reason"]["kind"].as_str().unwrap(), a["until"].as_i64().is_some())).collect();
    assert_eq!(out, [("Vega", "not_serving", false), ("Lyra", "limit", true)], "{engine}");
    assert_eq!((engine["left_pct"].as_f64(), engine["none_available"].as_bool(), engine["status"].as_str()), (Some(60.0), Some(false), Some("amber")), "{engine}");
}

#[tokio::test]
async fn an_account_paused_or_closed_on_the_meter_is_left_out_and_one_that_stopped_by_itself_stays() {
    let ledger = ledger_of(&["Nova", "Vega", "Lyra", "Orion"]);
    let statusline = json!({"pool": {"live": 1, "total": 3, "accounts": [live("Nova", 10.0, 40.0)]}});
    let settings = json!({"accounts": [
        {"name": "Nova", "paused": false, "closed": false},
        {"name": "Vega", "paused": true, "closed": false},
        {"name": "Lyra", "paused": false, "closed": true},
        {"name": "Orion", "paused": false, "closed": false}
    ]});
    let names = |v: &Value, list: &str| v["engines"][0][list].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let env = meter_env_with(ledger.clone(), statusline.clone(), Some(settings)).await;
    let (_, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!((names(&v, "accounts"), names(&v, "out")), (vec!["Nova".to_string(), "Orion".into()], vec!["Orion".to_string()]), "{v}");

    let env = meter_env_with(ledger, statusline, None).await;
    let (s, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!((s.as_u16(), names(&v, "out")), (200, vec!["Vega".to_string(), "Lyra".into(), "Orion".into()]), "without the settings nothing is hidden: {v}");
}

#[tokio::test]
async fn the_gemini_and_codex_accounts_of_the_meter_get_their_own_engine() {
    let week = |used: Value, reset: &str| json!({"usedPct": used, "resetAt": reset});
    let none = json!({"usedPct": null, "resetAt": null});
    let account = |name: &str, kind: &str, five: &Value, seven: Value| json!({"name": name, "kind": kind, "paused": false, "closed": false, "suspended": null, "fiveHour": five, "sevenDay": seven});
    let far = "2096-12-02T22:00:00.000Z";
    let mut paused = account("Orion", "codex", &none, week(json!(5), far));
    paused["paused"] = json!(true);
    let mut suspended = account("Rigel", "codex", &none, week(json!(5), far));
    suspended["suspended"] = json!({"reason": "terms", "since": null});
    let settings = json!({"accounts": [
        account("Nova", "claude", &none, week(json!(40), far)),
        account("Lyra", "gemini", &none, week(json!(25), far)),
        account("Vega", "codex", &week(json!(10), far), week(json!(30), far)),
        account("Deneb", "codex", &none, week(json!(null), "2020-01-01T00:00:00.000Z")),
        paused,
        suspended,
        account("Local", "local", &none, none.clone())
    ]});
    let env = meter_env_with(ledger_of(&["Nova"]), json!({"pool": {"accounts": [live("Nova", 10.0, 40.0)]}}), Some(settings)).await;
    let (_, v) = env.call("GET", "/api/usage", None).await;
    let engines: Vec<_> = v["engines"].as_array().unwrap().iter().map(|e| (e["key"].as_str().unwrap(), e["from"].as_str().unwrap(), e["left_pct"].as_f64(), e["accounts"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect::<Vec<_>>())).collect();
    assert_eq!(engines, [
        ("claude", "proxy", Some(60.0), vec!["Nova"]),
        ("codex", "proxy", Some(170.0), vec!["Vega", "Deneb", "Rigel"]),
        ("antigravity", "proxy", Some(75.0), vec!["Lyra"])
    ], "a week past its reset counts as unused, a paused account is left out: {v}");
    assert_eq!(v["engines"][1]["out"][0]["name"].as_str(), Some("Rigel"), "{v}");
}

#[tokio::test]
async fn a_meter_that_no_longer_gives_its_accounts_says_so_for_the_engines_it_gave() {
    let far = "2096-12-02T22:00:00.000Z";
    let answers = Arc::new(Mutex::new(Some(json!({"accounts": [{"name": "Lyra", "kind": "gemini", "fiveHour": null, "sevenDay": {"usedPct": 25, "resetAt": far}}]}))));
    let mut env = common::env().await;
    env.state.usage = Arc::new(Meter::new(Arc::new(MeterAnswers { ledger: ledger_of(&["Nova"]), statusline: json!({"pool": {"accounts": [live("Nova", 10.0, 40.0)]}}), settings: answers.clone() })));
    let states = |v: &Value| v["engines"].as_array().unwrap().iter().map(|e| format!("{} {}", e["key"].as_str().unwrap(), e["accounts"][0]["state"]["kind"].as_str().unwrap())).collect::<Vec<_>>();
    let (_, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!(states(&v), ["claude read", "antigravity read"], "{v}");
    *answers.lock().unwrap() = None;
    let (_, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!(states(&v), ["claude read", "antigravity failed"], "{v}");
}

#[tokio::test]
async fn no_account_at_all_is_said_in_words_and_is_no_error_and_no_bug() {
    let env = meter_env(ledger_of(&[]), json!({"pool": {"live": 0, "total": 0, "accounts": []}})).await;
    let (s, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!(s.as_u16(), 200, "{v}");
    let engine = &v["engines"][0];
    assert_eq!((engine["accounts"].as_array().map(Vec::len), engine["left_pct"].as_f64(), engine["none_available"].as_bool(), engine["status"].as_str()), (Some(0), None, Some(true), Some("red")), "{engine}");
    assert_eq!(engine["why"].as_str(), Some("no account on the usage service: add one there or sign one in"));
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s.as_u16(), 200, "{v}");
    nier::services::warming::refresh_limits(&env.state, nier::db::now_ms()).await;
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 0);
    let limits = env.state.usage.limits(nier::db::now_ms()).await.expect("no account is an answer, not a failure");
    assert!(limits.exhausted && limits.refuse.is_some(), "{limits:?}");
    let thread = env.new_thread("job").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    assert!(s.is_success(), "a message is still sent: {v}");
}

#[tokio::test]
async fn every_account_out_gives_no_account_available_with_when_one_comes_back() {
    let env = meter_env(ledger_of(&["Nova", "Vega"]), json!({"pool": {"live": 0, "total": 2, "accounts": [live("Vega", 100.0, 30.0)]}})).await;
    let (_, v) = env.call("GET", "/api/usage", None).await;
    let engine = &v["engines"][0];
    assert_eq!((engine["left_pct"].as_f64(), engine["none_available"].as_bool(), engine["status"].as_str(), engine["why"].as_str()), (None, Some(true), Some("red"), Some("no account available")), "{engine}");
    let out: Vec<_> = engine["out"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap(), a["reason"]["kind"].as_str().unwrap())).collect();
    assert_eq!(out, [("Nova", "not_serving"), ("Vega", "limit")]);
    assert!(env.state.usage.limits(nier::db::now_ms()).await.expect("an answer").exhausted);
}

#[tokio::test]
async fn a_status_line_without_an_account_list_says_nothing_about_who_serves() {
    let env = meter_env(ledger_of(&["Nova"]), json!({})).await;
    let (_, v) = env.call("GET", "/api/usage", None).await;
    let engine = &v["engines"][0];
    assert_eq!((engine["accounts"][0]["state"]["kind"].as_str(), engine["left_pct"].as_f64(), engine["none_available"].as_bool()), (Some("read"), Some(80.0), Some(false)), "{engine}");
}

async fn run_of(env: &common::Env, thread: i64, session: &str, model: &str, ts: i64, [input, cache_write, cache_read, output]: [i64; 4]) -> i64 {
    use nier::db::agent_runs as runs;
    use nier::engine::{EngineEvent, EngineEventKind};
    let asked = runs::NewRun { thread_id: thread, parent_run: None, depth: 1, engine: "codex".into(), model: "gpt-example".into(), effort: None, title: "look".into(), prompt: "look".into(), cwd: "/".into(), access: "read".into(), network: false, agreed_words: None, queued: false };
    let pool = &env.state.pool;
    let id = runs::insert(pool, &asked, ts).await.unwrap();
    runs::set_session(pool, id, session).await.unwrap();
    let usage = EngineEventKind::Usage { model: model.into(), input, cache_write, cache_read, output, message_id: "m1".into() };
    runs::append(pool, id, &EngineEvent { uuid: Some("u1".into()), ts: Some(ts), kind: usage }, ts).await.unwrap();
    runs::to_state(pool, id, &["running"], "done", None, ts).await.unwrap();
    id
}

async fn said_by_engine(env: &common::Env) -> Vec<(String, i64, i64)> {
    let (_, v) = env.call("GET", "/api/stats", None).await;
    let groups = v["page"]["groups"].as_array().unwrap();
    groups.iter().map(|g| (g["key"].as_str().unwrap().to_string(), g["tokens"].as_i64().unwrap(), g["cache_read_tokens"].as_i64().unwrap())).collect()
}

#[tokio::test]
async fn a_topics_tokens_hold_what_its_sub_agents_used_under_their_engine_and_model() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let garden = env.new_thread("garden").await;
    let today = nier::db::item_wake::local_midnights(&env.state.pool, nier::db::now_ms(), 7).await.unwrap()[6];
    record(&env, garden, 101, today, "session-garden", "claude-opus-5-5", [100, 200, 5000, 30]).await;
    let id = run_of(&env, garden, "session-run", "gpt-6-astra", today, [50, 0, 400, 5]).await;
    let topic = nier::db::topics::get_topic_by_name(&env.state.pool, "garden").await.unwrap().unwrap().id;
    nier::db::transcripts::upsert_nier(&env.state.pool, "codex", "session-run", topic, garden, "/", today).await.unwrap();

    assert_eq!(said_by_engine(&env).await, [("claude".to_string(), 330, 5000), ("codex".to_string(), 55, 400)]);
    let (_, v) = env.call("GET", "/api/stats", None).await;
    let codex = &v["page"]["groups"][1]["topics"][0];
    assert_eq!((codex["name"].as_str(), codex["models"][0]["tokens"].as_i64()), (Some("garden"), Some(55)), "{codex}");
    let listed = nier::db::warmups::sessions_by_topic(&env.state.pool, today).await.unwrap();
    assert_eq!(listed.iter().filter(|(_, session)| session == "session-run").count(), 1, "{listed:?}");
    let sums = nier::db::warmups::real_usage_by_session(&env.state.pool).await.unwrap();
    let of_run: Vec<_> = sums.iter().filter(|s| s.session_id == "session-run").map(|s| (s.topic_id, s.input, s.cache_write, s.cache_read, s.output)).collect();
    assert_eq!(of_run, [(topic, 50, 0, 400, 5)]);
    let (_, cost) = env.call("POST", &format!("/api/threads/{garden}/command"), Some(json!({"name": "cost"}))).await;
    assert!(cost["note"].as_str().unwrap().contains("385 new tokens"), "{cost}");

    for table in ["agent_run_events WHERE run_id", "agent_runs WHERE id"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table} = {id}"))).execute(&env.state.pool).await.unwrap();
    }
    assert_eq!(said_by_engine(&env).await, [("claude".to_string(), 330, 5000)]);
}
