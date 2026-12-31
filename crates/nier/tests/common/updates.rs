use super::Env;
use nier::db::update_prompts as db;
use nier::services::update_prompts::at_start;
use nier::services::update_prompts::file::{PromptFile, parse};
use serde_json::{Value, json};

pub const ITEMS: &str = "items: {kind: later, state: open, before_first_seen: true}";

pub fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub fn prompt_of(id: &str, may_change: &str, extra: &str, when: &str) -> PromptFile {
    let text = format!("---\nid: {id}\ntitle: Title {id}\nwhy: Why {id}\nmodel: sonnet\neffort: low\nmay_change: [{may_change}]\nnever_touches: private topics\n{extra}when:\n  {when}\n---\nDo {id}.\n");
    parse(leak(format!("2026-01-05-{id}.md")), leak(text)).unwrap()
}

pub fn prompt(id: &str) -> PromptFile {
    prompt_of(id, "tasks", "", ITEMS)
}

/// Makes these files the ones of this build, then starts.
pub async fn start(env: &mut Env, files: Vec<PromptFile>) {
    env.state.update_prompts = Box::leak(files.into_boxed_slice());
    at_start(&env.state, env.state.update_prompts).await.unwrap();
}

pub async fn topic(env: &Env, name: &str) -> i64 {
    let (status, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    assert_eq!(status, 200, "{t}");
    t["id"].as_i64().unwrap()
}

pub async fn later(env: &Env, topic: i64, text: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO items (kind, text, short, topic_id, owner, created, updated) VALUES ('later', ?1, ?1, ?2, 'person', 1, 1) RETURNING id").bind(text).bind(topic).fetch_one(&env.state.pool).await.unwrap()
}

pub async fn row(env: &Env, id: &str) -> db::PromptRow {
    db::get(&env.state.pool, id).await.unwrap().unwrap()
}

pub async fn set_state(env: &Env, id: &str, state: &str) {
    sqlx::query("UPDATE update_prompts SET state = ? WHERE id = ?").bind(state).bind(id).execute(&env.state.pool).await.unwrap();
}

pub async fn answer(env: &Env, id: &str, choice: &str, words: Option<&str>) -> (u16, Value) {
    let (status, v) = env.call("POST", &format!("/api/update-prompts/{id}/answer"), Some(json!({"choice": choice, "words": words}))).await;
    (status.as_u16(), v)
}

pub async fn views(env: &Env) -> Vec<Value> {
    let (status, v) = env.call("GET", "/api/update-prompts", None).await;
    assert_eq!(status, 200, "{v}");
    v.as_array().unwrap().clone()
}

pub async fn view(env: &Env, id: &str) -> Value {
    views(env).await.into_iter().find(|v| v["id"] == id).unwrap_or_else(|| panic!("no card {id}"))
}

/// State, blocking and body of an item.
pub async fn item(env: &Env, id: i64) -> (String, bool, String) {
    sqlx::query_as("SELECT state, blocking, coalesce(body, '') FROM items WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap()
}

/// Takes this computer's network away, or gives it back.
pub fn offline(env: &Env, off: bool) {
    let link = env.state.config.net_dir.join("wlo1");
    if off {
        std::fs::create_dir_all(link.join("device")).unwrap();
        std::fs::write(link.join("operstate"), "down\n").unwrap();
    } else {
        std::fs::remove_dir_all(link).unwrap();
    }
}
