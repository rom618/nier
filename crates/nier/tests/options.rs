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

/// Codex is the only engine installed; automatic items on, no usage service, no phone.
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
    assert_eq!(each(&view, "ticked"), json!({"auto-items": true, "codex": true, "antigravity": false, "pi": false, "usage": true, "notifications": null, "warming": true, "phone": false}));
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
    std::fs::write(&env.state.config.mirror_config_path, r#"{"host":"mirror","path":"/srv/copy"}"#).unwrap();
    let ticked = each(&options(&env).await, "ticked");
    assert_eq!([&ticked["auto-items"], &ticked["usage"], &ticked["phone"]], [&json!(false), &json!(true), &json!(true)]);
}

#[tokio::test]
async fn a_new_install_starts_from_the_defaults() {
    let env = common::env_with(computer).await;
    let view = options(&env).await;
    let defaults = json!({"auto-items": true, "codex": true, "antigravity": false, "pi": false, "usage": true, "notifications": true, "warming": true, "phone": false});
    assert_eq!(each(&view, "ticked"), defaults);
    assert_eq!(each(&view, "default"), defaults);
}

#[tokio::test]
async fn only_a_choice_the_server_reads_can_be_switched() {
    let env = common::env_with(computer).await;
    let applies = each(&options(&env).await, "applies");
    assert_eq!(applies, json!({"auto-items": false, "codex": false, "antigravity": false, "pi": false, "usage": false, "notifications": false, "warming": true, "phone": false}));
}

#[tokio::test]
async fn a_saved_choice_is_kept_and_marks_only_that_option_as_shown() {
    let mut env = common::env_with(computer).await;
    upgrade(&mut env).await;
    assert_eq!(put(&env, "codex", json!({"ticked": false})).await, 200);
    assert_eq!(put(&env, "codex", json!({})).await, 200);
    assert_eq!(put(&env, "warming", json!({})).await, 200);
    let view = options(&env).await;
    assert_eq!(each(&view, "ticked"), json!({"auto-items": true, "codex": false, "antigravity": false, "pi": false, "usage": true, "notifications": null, "warming": true, "phone": false}));
    assert_eq!(each(&view, "shown"), json!({"auto-items": false, "codex": true, "antigravity": false, "pi": false, "usage": false, "notifications": false, "warming": true, "phone": false}));
    let warming = q::list(&env.state.pool, "").await.unwrap().into_iter().find(|row| row.id == "warming").unwrap();
    assert_eq!(warming.ticked, None, "seen but not chosen: still read from the computer");
    assert_eq!(offered_engines(&env).await, ["claude-code", "pi", "codex", "agy"], "a saved choice switches nothing yet");
    assert_eq!(put(&env, "nothing", json!({"ticked": true})).await, 404);
}

#[tokio::test]
async fn what_cannot_run_here_is_unticked_and_cannot_be_ticked() {
    let env = common::env_with(|c| {
        computer(c);
        c.claude_code_only = true;
    })
    .await;
    let view = options(&env).await;
    let codex = view["options"].as_array().unwrap().iter().find(|o| o["id"] == "codex").unwrap();
    assert_eq!((&codex["ticked"], &codex["default"]), (&json!(false), &json!(false)));
    assert!(codex["unavailable"].as_str().unwrap().contains("Codex"), "{codex}");
    assert_eq!(put(&env, "codex", json!({"ticked": true})).await, 400);
    assert_eq!(put(&env, "codex", json!({})).await, 200);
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
