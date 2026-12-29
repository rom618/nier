mod common;
use nier::db::{engine_costs, now_ms};
use serde_json::{Value, json};

async fn env() -> (common::Env, i64, i64) {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let (garden, atlas) = (env.new_thread("garden").await, env.new_thread("atlas").await);
    (env, garden, atlas)
}

async fn said(env: &common::Env, thread: i64, session: &str, usd: f64) {
    engine_costs::add(&env.state.pool, thread, session, usd, now_ms()).await.unwrap();
}

async fn kept(env: &common::Env) -> f64 {
    sqlx::query_scalar("SELECT TOTAL(usd) FROM engine_costs").fetch_one(&env.state.pool).await.unwrap()
}

async fn claude(env: &common::Env) -> Value {
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200, "{v}");
    v["page"]["groups"][0].clone()
}

#[tokio::test]
async fn only_the_increases_of_a_session_s_figure_count_and_a_clear_starts_again() {
    let (env, garden, _) = env().await;
    for usd in [0.5, 0.5, 2.0, 0.25, 1.0] {
        said(&env, garden, "s1", usd).await;
    }
    assert!((kept(&env).await - 3.0).abs() < 1e-9, "2.0, then 0.25 after a clear, then 0.75 more: {}", kept(&env).await);
}

#[tokio::test]
async fn a_session_that_ran_before_nier_kept_costs_starts_from_its_first_figure() {
    let (env, garden, _) = env().await;
    sqlx::query("INSERT INTO engine_cost_last (session_id, at) VALUES ('old', 0)").execute(&env.state.pool).await.unwrap();
    said(&env, garden, "old", 40.0).await;
    said(&env, garden, "old", 41.5).await;
    assert!((kept(&env).await - 1.5).abs() < 1e-9);
}

#[tokio::test]
async fn an_api_key_shows_money_per_topic_its_warm_part_and_no_share_of_a_limit() {
    let (env, garden, atlas) = env().await;
    said(&env, garden, "s1", 3.0).await;
    said(&env, atlas, "s2", 1.0).await;
    let now = now_ms();
    for (seq, model) in [(101, "claude-opus-5-5"), (102, "claude-sonnet-5-6")] {
        let body = json!({"model": model, "input": 0, "cache_write": 0, "cache_read": 0, "output": 100, "session_id": "s1"});
        sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (?, ?, ?, 'usage', 'assistant', ?, 1)").bind(garden).bind(seq).bind(now).bind(body.to_string()).execute(&env.state.pool).await.unwrap();
    }
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, (SELECT topic_id FROM threads WHERE id = ?), 's1', ?, 1, 0, 0, 100)").bind(garden).bind(garden).bind(now).execute(&env.state.pool).await.unwrap();
    let g = claude(&env).await;
    assert_eq!((g["about"].as_str(), g["currency"].as_str(), g["week_eur"].as_f64(), g["today_eur"].as_f64(), g["total_pct"].as_f64()), (Some("money"), Some("$"), Some(4.0), Some(4.0), None), "{g}");
    let topics = g["topics"].as_array().unwrap();
    assert_eq!(topics.iter().map(|t| (t["name"].as_str().unwrap(), t["eur"].as_f64().unwrap(), t["pct"].is_null())).collect::<Vec<_>>(), [("garden", 3.0, true), ("atlas", 1.0, true)]);
    // The warm-up ran on the session's last model: 100 of sonnet against 100 of opus and 100 of sonnet.
    assert!((topics[0]["warm_eur"].as_f64().unwrap() - 3.0 * 10.0 / 40.0).abs() < 1e-9, "{g}");
    assert_eq!((topics[1]["warm_eur"].as_f64(), topics[1]["models"].is_null()), (Some(0.0), true));
    assert!(g["days"][0]["eur"].is_null() && g["days"][6]["eur"].as_f64() == Some(4.0), "a day before the first cost is blank: {g}");
    assert!(g["accounts"].as_array().unwrap().is_empty() && g["week_pct"].is_null());
}
