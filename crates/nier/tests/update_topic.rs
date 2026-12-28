mod common;
use common::Env;
use nier::services::agent_keys;
use nier::services::topic_messages::{self, Target};
use nier::services::topics;
use serde_json::{Value, json};
use std::borrow::Cow;

async fn make(env: &Env, name: &str, kind: &str) -> (i64, i64) {
    let (status, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(status, 200, "{t}");
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn listed(env: &Env) -> Vec<Value> {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().clone()
}

async fn view(env: &Env, id: i64) -> Value {
    listed(env).await.into_iter().find(|t| t["id"] == id).unwrap()
}

#[tokio::test]
async fn the_update_topic_is_made_once_and_found_again_after_a_rename() {
    let env = common::env().await;
    let id = topics::ensure_update(&env.state).await.unwrap();
    assert_eq!(topics::ensure_update(&env.state).await.unwrap(), id);
    let all = listed(&env).await;
    assert_eq!(all.len(), 1);
    assert_eq!((all[0]["name"].as_str(), all[0]["kind"].as_str(), all[0]["role"].as_str()), (Some("nier-update"), Some("area"), Some("update")));
    sqlx::query("UPDATE topics SET name = 'something else' WHERE id = ?").bind(id).execute(&env.state.pool).await.unwrap();
    assert_eq!(topics::ensure_update(&env.state).await.unwrap(), id);
    assert_eq!(listed(&env).await.len(), 1);
}

#[tokio::test]
async fn a_user_topic_with_that_name_is_left_alone() {
    let env = common::env().await;
    let (mine, _) = make(&env, "nier-update", "task").await;
    let id = topics::ensure_update(&env.state).await.unwrap();
    assert_ne!(id, mine);
    let user = view(&env, mine).await;
    assert_eq!((user["name"].as_str(), user["kind"].as_str(), user["role"].as_str()), (Some("nier-update"), Some("task"), None));
    assert_eq!(view(&env, id).await["name"], "nier-update-nier");
}

#[tokio::test]
async fn the_update_topic_cannot_be_renamed_merged_moved_split_or_archived() {
    let env = common::env().await;
    let id = topics::ensure_update(&env.state).await.unwrap();
    let thread = view(&env, id).await["threads"][0]["id"].as_i64().unwrap();
    let (user, user_thread) = make(&env, "garden", "task").await;
    let (area, _) = make(&env, "home", "area").await;
    let key = agent_keys::create(&env.state.pool, "writer", "write").await.unwrap();
    let auth = format!("Bearer {key}");
    let agent = [
        (format!("/api/agent/topics/{id}/rename"), json!({"name": "other", "dry_run": false})),
        (format!("/api/agent/topics/{id}/archive"), json!({"dry_run": false})),
        (format!("/api/agent/topics/{id}/merge"), json!({"into": "garden", "dry_run": false})),
        (format!("/api/agent/topics/{user}/merge"), json!({"into": "nier-update", "dry_run": false})),
        (format!("/api/agent/topics/{id}/move"), json!({"area": "home", "dry_run": false})),
        (format!("/api/agent/topics/{user}/move"), json!({"area": "nier-update", "dry_run": false})),
        (format!("/api/agent/threads/{thread}/move"), json!({"to": "garden", "dry_run": false})),
        (format!("/api/agent/threads/{user_thread}/move"), json!({"to": "nier-update", "dry_run": false})),
    ];
    for (path, body) in agent {
        let (status, v) = env.call_with("POST", &path, Some(body), &[("authorization", auth.as_str())]).await;
        assert_eq!(status, 409, "{path} {v}");
        assert!(v.to_string().contains("Nier's own topic"), "{path} {v}");
    }
    let person = [
        (format!("/api/topics/{id}/kind"), Some(json!({"kind": "task"}))),
        (format!("/api/topics/{id}/archive"), None),
        (format!("/api/topics/{id}/split"), Some(json!({"parts": [{"name": "piece", "threads": [thread]}], "dry_run": false}))),
    ];
    for (path, body) in person {
        let (status, v) = env.call("POST", &path, body).await;
        assert_eq!(status, 409, "{path} {v}");
        assert!(v.to_string().contains("Nier's own topic"), "{path} {v}");
    }
    let after = view(&env, id).await;
    assert_eq!((after["name"].as_str(), after["kind"].as_str(), after["state"].as_str()), (Some("nier-update"), Some("area"), Some("active")));
    assert_eq!(after["threads"].as_array().unwrap().len(), 1);
    assert_eq!(listed(&env).await.len(), 3);
    assert_eq!(view(&env, area).await["threads"].as_array().unwrap().len(), 1);
    let (status, v) = env.call_with("POST", &format!("/api/agent/threads/{thread}/rename"), Some(json!({"title": "Update of May", "dry_run": false})), &[("authorization", auth.as_str())]).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(view(&env, id).await["threads"][0]["title"], "Update of May");
}

#[tokio::test]
async fn other_topics_send_it_no_work() {
    let env = common::env().await;
    let id = topics::ensure_update(&env.state).await.unwrap();
    let (_, from) = make(&env, "garden", "task").await;
    let names: Vec<String> = topics::chat_topic_list(&env.state, 500).await.unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["garden"]);
    nier::db::slots::replace(&env.state.pool, &[Some(id)]).await.unwrap();
    let text = id.to_string();
    for target in [Target { topic: Some(&text), slot: None, thread: None }, Target { topic: None, slot: Some(1), thread: None }] {
        let err = topic_messages::send(&env.state, from, target, "do this").await.unwrap_err();
        assert!(err.to_string().contains("takes no work"), "{err}");
    }
    let by_name = topic_messages::send(&env.state, from, Target { topic: Some("nier-update"), slot: None, thread: None }, "do this").await;
    assert!(by_name.unwrap_err().to_string().contains("no active topic"));
}

#[tokio::test]
async fn migration_53_keeps_every_row_and_allows_one_open_run() {
    let dir = tempfile::tempdir().unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 53).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    for sql in [
        "INSERT INTO topics (id, name, kind, folder, created, updated) VALUES (1, 'garden', 'task', '/t/1', 1, 1), (2, 'home', 'area', '/t/2', 1, 1)",
        "INSERT INTO threads (id, topic_id, title, created) VALUES (10, 1, 'garden', 1), (20, 2, 'home', 1)",
        "INSERT INTO items (id, kind, text, short, topic_id, thread_id, created, updated) VALUES (100, 'later', 'water', 'water', 1, 10, 1, 1), (101, 'check', 'gate', 'gate', 2, 20, 1, 1)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let dump = "SELECT group_concat(line, ';') FROM (SELECT 't' || id || name || kind || state AS line FROM topics UNION ALL SELECT 'h' || id || topic_id || title FROM threads UNION ALL SELECT 'i' || id || kind || text || topic_id || state FROM items)";
    let before: String = sqlx::query_scalar(dump).fetch_one(&pool).await.unwrap();
    full.run(&pool).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, String>(dump).fetch_one(&pool).await.unwrap(), before);
    sqlx::query("INSERT INTO update_prompts (id, title, state, seen) VALUES ('p', 'P', 'accepted', 1)").execute(&pool).await.unwrap();
    let open = "INSERT INTO update_runs (prompt_id, thread_id, started) VALUES ('p', 10, 1)";
    sqlx::query(open).execute(&pool).await.unwrap();
    assert!(sqlx::query(open).execute(&pool).await.is_err(), "a second open run");
    sqlx::query("UPDATE update_runs SET ended = 2").execute(&pool).await.unwrap();
    sqlx::query(open).execute(&pool).await.unwrap();
}
