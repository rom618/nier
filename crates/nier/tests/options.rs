mod common;
use nier::config::{Config, UsageConfig};
use nier::db::options as q;
use serde_json::{Map, Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::borrow::Cow;

/// Replaces the database by one from before the options, with a topic in it, brought to this schema.
async fn upgrade(env: &mut common::Env) {
    let path = env.dir.path().join("before-options.db");
    let pool = SqlitePoolOptions::new().max_connections(4).connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true)).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 52).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('garden', 'task', 'active', '/t/1', 1, 1)").execute(&pool).await.unwrap();
    full.run(&pool).await.unwrap();
    env.state.pool = pool;
}

/// Codex is the only engine installed; automatic items on, no usage service.
fn computer(c: &mut Config) {
    c.codex_bin = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    c.agy_bin = "nier-test-no-such-program".into();
    c.pi_bin = c.topics_dir.with_file_name("no-pi").to_string_lossy().into_owned();
    c.usage = UsageConfig::None;
    c.auto_items = true;
}

fn each(view: &Value, field: &str) -> Value {
    Value::Object(view["options"].as_array().unwrap().iter().map(|o| (o["id"].as_str().unwrap().to_string(), o[field].clone())).collect::<Map<_, _>>())
}

async fn options(env: &common::Env) -> Value {
    let (status, view) = env.call("GET", "/api/options", None).await;
    assert_eq!(status, 200, "{view}");
    view
}

async fn put(env: &common::Env, id: &str, body: Value) -> u16 {
    env.call("PUT", &format!("/api/options/{id}"), Some(body)).await.0.as_u16()
}

async fn offered_engines(env: &common::Env) -> Vec<String> {
    let (_, engines) = env.call("GET", "/api/engines", None).await;
    engines.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn an_existing_install_keeps_what_is_on_today_and_nothing_is_written() {
    let mut env = common::env_with(computer).await;
    upgrade(&mut env).await;
    let view = options(&env).await;
    assert_eq!(each(&view, "ticked"), json!({"auto-items": true, "codex": true, "antigravity": false, "pi": false, "usage": true, "notifications": null, "warming": true, "coding": false}));
    assert!(each(&view, "shown").as_object().unwrap().values().all(|shown| shown == false), "{view}");
    assert_eq!(offered_engines(&env).await, ["claude-code", "pi", "codex", "agy"]);
    assert_eq!(q::list(&env.state.pool, "").await.unwrap(), Vec::new());
}

#[tokio::test]
async fn an_existing_install_follows_this_computers_settings() {
    let mut env = common::env_with(|c| {
        computer(c);
        c.auto_items = false;
        c.usage = UsageConfig::Meter { url: "http://usage.invalid".into(), key_path: c.topics_dir.with_file_name("usage-key") };
    })
    .await;
    upgrade(&mut env).await;
    let ticked = each(&options(&env).await, "ticked");
    assert_eq!([&ticked["auto-items"], &ticked["usage"]], [&json!(false), &json!(true)]);
}

#[tokio::test]
async fn a_new_install_starts_from_the_defaults() {
    let env = common::env_with(computer).await;
    let view = options(&env).await;
    let defaults = json!({"auto-items": true, "codex": true, "antigravity": false, "pi": false, "usage": true, "notifications": true, "warming": true, "coding": false});
    assert_eq!(each(&view, "ticked"), defaults);
    assert_eq!(each(&view, "default"), defaults);
}

#[tokio::test]
async fn phone_access_is_not_listed() {
    let env = common::env_with(computer).await;
    let view = options(&env).await;
    let ids: Vec<&str> = view["options"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["auto-items", "codex", "antigravity", "pi", "usage", "notifications", "warming", "coding"]);
}

#[tokio::test]
async fn every_row_can_be_switched_and_says_when_the_change_applies() {
    let env = common::env_with(computer).await;
    let view = options(&env).await;
    for option in view["options"].as_array().unwrap() {
        assert!(option.get("applies").is_none(), "{option}");
        let (engine, help) = (option["group"] == "Engines" || option["id"] == "coding", option["description"].as_str().unwrap());
        match option["unavailable"].is_string() {
            true => assert!(!help.contains("applies"), "{help}"),
            false => assert!(help.ends_with(if engine { "; applies to new conversations, running ones go on" } else { "; applies at once" }), "{help}"),
        }
    }
}

#[tokio::test]
async fn usage_unticked_answers_that_it_is_off_also_after_a_restart() {
    let env = common::env_with(computer).await;
    let usage = async || env.call("GET", "/api/usage", None).await.1;
    assert!(usage().await.get("off").is_none());
    assert_eq!(put(&env, "usage", json!({"ticked": false})).await, 200);
    assert_eq!(usage().await, json!({"engines": [], "off": true}));
    assert_eq!(put(&env, "usage", json!({"ticked": true})).await, 200);
    assert!(usage().await.get("off").is_none());
    q::save(&env.state.pool, "", "usage", Some(false), None).await.unwrap();
    nier::services::options::load(&env.state).await;
    assert_eq!(usage().await["off"], true);
}

#[tokio::test]
async fn a_configured_usage_source_wins_over_the_saved_choice() {
    let env = common::env_with(|c| {
        computer(c);
        c.usage = UsageConfig::Meter { url: "http://usage.invalid".into(), key_path: c.topics_dir.with_file_name("usage-key") };
    })
    .await;
    assert_eq!(put(&env, "usage", json!({"ticked": false})).await, 200);
    let view = options(&env).await;
    assert_eq!((each(&view, "ticked")["usage"].clone(), each(&view, "set_by")["usage"].clone()), (json!(true), json!("NIER_USAGE")));
    assert!(env.call("GET", "/api/usage", None).await.1.get("off").is_none());
}

#[tokio::test]
async fn a_saved_choice_is_kept_and_marks_only_that_option_as_shown() {
    let mut env = common::env_with(computer).await;
    upgrade(&mut env).await;
    assert_eq!(put(&env, "codex", json!({"ticked": false})).await, 200);
    assert_eq!(put(&env, "codex", json!({})).await, 200);
    assert_eq!(put(&env, "warming", json!({})).await, 200);
    let view = options(&env).await;
    assert_eq!(each(&view, "ticked"), json!({"auto-items": true, "codex": false, "antigravity": false, "pi": false, "usage": true, "notifications": null, "warming": true, "coding": false}));
    assert_eq!(each(&view, "shown"), json!({"auto-items": false, "codex": true, "antigravity": false, "pi": false, "usage": false, "notifications": false, "warming": true, "coding": false}));
    let warming = q::list(&env.state.pool, "").await.unwrap().into_iter().find(|row| row.id == "warming").unwrap();
    assert_eq!(warming.ticked, None, "seen but not chosen: still read from the computer");
    assert_eq!(put(&env, "nothing", json!({"ticked": true})).await, 404);
}

#[tokio::test]
async fn an_engine_that_is_not_installed_is_unticked_says_where_to_get_it_and_cannot_be_ticked() {
    let env = common::env_with(computer).await;
    let view = options(&env).await;
    let agy = view["options"].as_array().unwrap().iter().find(|o| o["id"] == "antigravity").unwrap();
    assert_eq!((&agy["ticked"], &agy["default"]), (&json!(false), &json!(false)));
    assert!(agy["unavailable"].as_str().unwrap().contains("install it from https://antigravity.google/"), "{agy}");
    assert_eq!(put(&env, "antigravity", json!({"ticked": true})).await, 400);
    assert_eq!(put(&env, "antigravity", json!({})).await, 200);
}

#[tokio::test]
async fn an_engine_this_platform_cannot_run_is_not_listed() {
    let env = common::env_with(|c| {
        computer(c);
        c.claude_code_only = true;
    })
    .await;
    let view = options(&env).await;
    let ids: Vec<&str> = view["options"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["auto-items", "usage", "notifications", "warming", "coding"]);
}

/// The engines the app may offer for a new conversation.
async fn switched_on(env: &common::Env) -> Vec<String> {
    let (_, engines) = env.call("GET", "/api/engines", None).await;
    engines.as_array().unwrap().iter().filter(|e| e["switched_off"] != true).map(|e| e["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn an_engine_switched_off_takes_no_new_conversation_and_its_running_ones_go_on() {
    let env = common::env_with(computer).await;
    let area = env.call("POST", "/api/topics", Some(json!({"name": "garden", "kind": "area", "engine": "codex"}))).await.1;
    let (area_id, codex_thread) = (area["id"].as_i64().unwrap(), area["threads"][0]["id"].as_i64().unwrap());
    let shed = env.call("POST", "/api/topics", Some(json!({"name": "shed", "kind": "task"}))).await.1;
    let other = shed["threads"][0]["id"].as_i64().unwrap();
    assert!(switched_on(&env).await.contains(&"codex".to_string()));

    assert_eq!(put(&env, "codex", json!({"ticked": false})).await, 200);
    assert_eq!(switched_on(&env).await, ["claude-code", "pi", "agy"]);
    assert_eq!(offered_engines(&env).await, ["claude-code", "pi", "codex", "agy"], "still listed: its conversations keep their label");

    for (path, body) in [
        ("/api/topics".to_string(), json!({"name": "attic", "kind": "task", "engine": "codex"})),
        (format!("/api/threads/{other}/engine"), json!({"engine": "codex"})),
        (format!("/api/topics/{}/engine", shed["id"]), json!({"engine": "codex"})),
    ] {
        let (status, answer) = env.call("POST", &path, Some(body)).await;
        assert_eq!(status, 400, "{path}: {answer}");
        assert!(answer.to_string().contains("Codex is switched off"), "{path}: {answer}");
    }
    for path in [format!("/api/threads/{codex_thread}/engine"), format!("/api/topics/{area_id}/engine")] {
        let (status, answer) = env.call("POST", &path, Some(json!({"engine": "codex"}))).await;
        assert_eq!(status, 200, "nothing changes: {path}: {answer}");
    }

    let (status, sent) = env.call("POST", &format!("/api/threads/{codex_thread}/messages"), Some(json!({"text": "carry on"}))).await;
    assert_eq!(status, 200, "{sent}");
    env.wait_delivery(codex_thread, sent["event_id"].as_i64().unwrap(), "delivered").await;

    assert_eq!(put(&env, "codex", json!({"ticked": true})).await, 200);
    assert_eq!(env.call("POST", "/api/topics", Some(json!({"name": "attic", "kind": "task", "engine": "codex"}))).await.0, 200);
}

#[tokio::test]
async fn a_new_thread_of_a_topic_whose_engine_is_off_starts_on_claude_code() {
    let env = common::env_with(computer).await;
    let area = env.call("POST", "/api/topics", Some(json!({"name": "garden", "kind": "area", "engine": "codex"}))).await.1;
    assert_eq!(put(&env, "codex", json!({"ticked": false})).await, 200);
    let (status, view) = env.call("POST", "/api/topics", Some(json!({"name": "fence", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(status, 200, "{view}");
    let fence = view["threads"].as_array().unwrap().iter().find(|t| t["title"] == "fence").unwrap();
    assert_eq!(fence["engine"], "claude-code");
}

#[tokio::test]
async fn the_store_holds_an_option_of_a_list_with_a_value() {
    let env = common::env_with(computer).await;
    let pool = &env.state.pool;
    q::save(pool, "coding", "codex", Some(true), Some("3")).await.unwrap();
    q::save(pool, "coding", "codex", None, None).await.unwrap();
    let kept = q::OptionRow { id: "codex".into(), shown: true, ticked: Some(true), value: Some("3".into()) };
    assert_eq!(q::list(pool, "coding").await.unwrap(), [kept]);
    assert_eq!(each(&options(&env).await, "shown")["codex"], false, "the form's codex is another option");
}
