mod common;
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::borrow::Cow;
use std::path::Path;

const RELEASED: i64 = 56;

/// A database as version 0.2.0 leaves it, with a row in each table the next version reads or changes.
async fn database_of_0_2(path: &Path, now: i64) {
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(path).create_if_missing(true).foreign_keys(true)).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version <= RELEASED).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    let usage = json!({"model": "claude-opus-5-5", "input": 100, "cache_write": 0, "cache_read": 7, "output": 20, "session_id": "session-garden"}).to_string();
    let run_usage = json!({"Usage": {"model": "gpt-6-astra", "input": 50, "cache_write": 0, "cache_read": 4, "output": 5, "message_id": "m1"}}).to_string();
    for sql in [
        "INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (1, 'garden', 'task', 'active', '/t/1', ?1, ?1)",
        "INSERT INTO threads (id, topic_id, title, state, depth, created, engine) VALUES (1, 1, 'garden', 'active', 0, ?1, 'claude-code')",
        "INSERT INTO workers (thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (1, 'claude-code', 'session-garden', 'x', 'h', 'dead', ?1, ?1)",
        "INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (1, 1, ?1, 'usage', 'assistant', ?2, 1)",
        "INSERT INTO transcripts (id, engine, session_id, agent_id, path, origin, state, topic_id, thread_id, started, scanned) VALUES (1, 'claude-code', 'session-garden', '', '/old.jsonl', 'nier', 'linked', 1, 1, ?1, ?1)",
        "INSERT INTO agent_runs (id, thread_id, depth, engine, model, title, prompt, cwd, access, network, state, created, started, ended) VALUES (1, 1, 1, 'codex', 'gpt-6-astra', 'look', 'look', '/', 'read', 0, 'done', ?1, ?1, ?1)",
        "INSERT INTO agent_run_events (run_id, seq, ts, kind_json) VALUES (1, 1, ?1, ?3)",
        "INSERT INTO options (grp, id, shown, ticked) VALUES ('', 'codex', 1, 0)",
        "INSERT INTO phones (name, key_hash, rights, created, last_seen) VALUES ('pocket', 'k', 'phone', ?1, ?1)",
    ] {
        let mut query = sqlx::query(sql).bind(now);
        if sql.contains("?2") {
            query = query.bind(&usage);
        } else if sql.contains("?3") {
            query = query.bind(None::<String>).bind(&run_usage);
        }
        query.execute(&pool).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    pool.close().await;
}

#[tokio::test]
async fn a_database_of_0_2_keeps_its_rows_and_the_new_screens_read_them() {
    let old = tempfile::tempdir().unwrap();
    let file = old.path().join("old.db");
    let now = nier::db::now_ms();
    database_of_0_2(&file, now).await;
    let env = common::env_with(|c| {
        c.usage = nier::config::UsageConfig::None;
        std::fs::copy(&file, &c.db_path).unwrap();
    })
    .await;
    let pool = &env.state.pool;

    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE version > ? ORDER BY version").bind(RELEASED).fetch_all(pool).await.unwrap();
    let known: Vec<i64> = sqlx::migrate!("./migrations").iter().map(|m| m.version).filter(|v| *v > RELEASED).collect();
    assert_eq!(applied, known);
    assert_eq!(sqlx::query_scalar::<_, String>("PRAGMA integrity_check").fetch_one(pool).await.unwrap(), "ok");
    assert!(sqlx::query("PRAGMA foreign_key_check").fetch_all(pool).await.unwrap().is_empty());

    let run = nier::db::agent_runs::get(pool, 1).await.unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.managed_profile, run.applied_network), ("done", None, None));
    let unread: (i64, String, String) = sqlx::query_as("SELECT usage_offset, usage_last, usage_model FROM transcripts WHERE id = 1").fetch_one(pool).await.unwrap();
    assert_eq!(unread, (0, String::new(), String::new()));
    nier::db::engine_costs::add(pool, 1, "session-garden", 3.0, now).await.unwrap();
    assert!(nier::db::engine_costs::since(pool, 0).await.unwrap().is_empty(), "what a session cost before the update is not spent now");

    let (s, v) = env.call("GET", "/api/stats", None).await;
    let groups: Vec<_> = v["page"]["groups"].as_array().unwrap().iter().map(|g| (g["key"].as_str().unwrap(), g["tokens"].as_i64())).collect();
    assert_eq!((s.as_u16(), groups), (200, vec![("claude", Some(120)), ("codex", Some(55))]), "{v}");
    let (s, v) = env.call("GET", "/api/threads/1/subagents", None).await;
    assert_eq!((s.as_u16(), v[0]["id"].as_str()), (200, Some("1-run1")), "{v}");
    let (s, v) = env.call("GET", "/api/phones", None).await;
    assert_eq!((s.as_u16(), v["phones"][0]["name"].as_str()), (200, Some("pocket")), "{v}");
    let (s, v) = env.call("GET", "/api/options", None).await;
    let codex = v["options"].as_array().unwrap().iter().find(|o| o["id"] == "codex").unwrap();
    assert_eq!((s.as_u16(), codex["ticked"].as_bool()), (200, Some(false)), "{v}");
    let (s, v) = env.call("GET", "/api/rules", None).await;
    assert!(s == 200 && v["rules"].as_array().is_some_and(|rules| !rules.is_empty()), "{v}");
}
