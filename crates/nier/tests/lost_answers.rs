mod common;
use nier::db::items::NewItem;
use nier::engine::InputBox;
use nier::services::{items, workers};
use serde_json::{Value, json};
use std::time::Duration;

/// Noon UTC on 9 September 2001, the same day in every time zone.
const LONG_AGO: i64 = 1_000_036_800_000;

async fn setup() -> (common::Env, i64, i64) {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    (env, t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

/// The same with a worker already started and idle.
async fn started() -> (common::Env, i64, i64) {
    let (env, topic, thread) = setup().await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hello"}))).await;
    env.wait_sent("nier-1", 2).await;
    env.idle(thread).await;
    (env, topic, thread)
}

async fn question(env: &common::Env, topic: i64, thread: i64, text: &str) -> i64 {
    let n = NewItem { kind: "question".into(), text: text.into(), short: text.into(), topic_id: Some(topic), thread_id: Some(thread), blocking: true, allow_other: true, ..Default::default() };
    items::create(&env.state, n).await.unwrap().id
}

async fn answer(env: &common::Env, id: i64, body: Value) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(body)).await;
    (s.as_u16(), v)
}

/// The messages any worker got that hold this.
fn got(env: &common::Env, part: &str) -> Vec<String> {
    env.engine.names().iter().flat_map(|n| env.engine.sent(n)).filter(|t| t.contains(part) && !t.contains("bootstrap")).collect()
}

async fn state_of(env: &common::Env, id: i64) -> String {
    nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap().state
}

async fn results_events(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "results").count()
}

/// Nier's periodic check, run as it would be a minute from now.
async fn sweep(env: &common::Env) {
    workers::sweep_once(&env.state, nier::db::now_ms() + 60_000).await;
}

async fn closed(env: &common::Env, id: i64) {
    common::wait_for("the answer being delivered", async || state_of(env, id).await == "closed").await;
}

#[tokio::test]
async fn an_answer_is_delivered_though_the_window_gave_the_request_up() {
    let (env, topic, thread) = started().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    env.engine.set_input_box("nier-1", InputBox::Dialog);
    let path = format!("/api/items/{id}/answer");
    let gone = tokio::time::timeout(Duration::from_millis(300), env.call("POST", &path, Some(json!({"choice": "Yes"})))).await;
    assert!(gone.is_err(), "the delivery waits for the dialog: {gone:?}");
    env.engine.set_input_box("nier-1", InputBox::Text(String::new()));
    closed(&env, id).await;
    assert_eq!(got(&env, &format!("- Item #{id}: Yes")).len(), 1);
}

#[tokio::test]
async fn an_answer_that_waits_long_is_shown_waiting_not_closed() {
    let (env, topic, thread) = started().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    env.engine.set_input_box("nier-1", InputBox::Dialog);
    let (s, v) = answer(&env, id, json!({"choice": "Yes"})).await;
    assert_eq!((s, v["state"].as_str(), v["closed"].is_null()), (200, Some("selected"), true), "{v}");
    sweep(&env).await;
    env.engine.set_input_box("nier-1", InputBox::Text(String::new()));
    closed(&env, id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((got(&env, "My answers in Nier:").len(), results_events(&env, thread).await), (1, 1));
}

#[tokio::test]
async fn an_answer_that_was_refused_is_sent_by_the_sweep_once() {
    let (env, topic, thread) = started().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    nier::db::topics::set_thread_state(&env.state.pool, thread, "paused").await.unwrap();
    let (s, v) = answer(&env, id, json!({"choice": "Yes", "also": "and hurry"})).await;
    assert_eq!((s, v["state"].as_str()), (200, Some("selected")), "{v}");
    sweep(&env).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(state_of(&env, id).await, "selected", "a paused conversation is left alone");
    nier::db::topics::set_thread_state(&env.state.pool, thread, "active").await.unwrap();
    workers::sweep_once(&env.state, nier::db::now_ms()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(state_of(&env, id).await, "selected", "a fresh answer is left to whoever is sending it");
    sweep(&env).await;
    closed(&env, id).await;
    sweep(&env).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent = got(&env, "My answers in Nier:");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(&format!("- Item #{id}: Yes\nAlso: and hurry")), "{}", sent[0]);
}

#[tokio::test]
async fn answers_leaving_together_keep_each_extra_line_in_the_order_given() {
    let (env, topic, thread) = started().await;
    let first = question(&env, topic, thread, "Deploy?").await;
    let second = question(&env, topic, thread, "Publish?").await;
    nier::db::topics::set_thread_state(&env.state.pool, thread, "paused").await.unwrap();
    answer(&env, second, json!({"choice": "No", "also": "and hurry"})).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    answer(&env, first, json!({"choice": "Yes", "also": "then tell me"})).await;
    assert_eq!((state_of(&env, first).await.as_str(), state_of(&env, second).await.as_str()), ("selected", "selected"));
    nier::db::topics::set_thread_state(&env.state.pool, thread, "active").await.unwrap();
    sweep(&env).await;
    closed(&env, first).await;
    closed(&env, second).await;
    let sent = got(&env, "My answers in Nier:");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(&format!("- Item #{first}: Yes\n- Item #{second}: No\nAlso: and hurry\nAlso: then tell me")), "{}", sent[0]);
    let entry = env.events(thread).await.into_iter().find(|e| e["kind"] == "results").unwrap();
    assert_eq!(entry["body"]["also"], "and hurry\nAlso: then tell me", "{entry}");
    assert!(entry["body"]["text"].as_str().unwrap().contains("Also: and hurry\nAlso: then tell me"), "{entry}");
}

#[tokio::test]
async fn an_answer_lost_while_typing_is_typed_again_without_a_second_entry_in_the_conversation() {
    let (env, topic, thread) = started().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    env.engine.set_input_box("nier-1", InputBox::Dialog);
    let (s, _) = tokio::join!(answer(&env, id, json!({"choice": "Yes"})), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        env.engine.die("nier-1");
    });
    assert_eq!((s.0, state_of(&env, id).await.as_str()), (200, "selected"));
    assert_eq!(results_events(&env, thread).await, 1);
    sweep(&env).await;
    closed(&env, id).await;
    assert_eq!((got(&env, &format!("- Item #{id}: Yes")).len(), results_events(&env, thread).await), (1, 1));
}

#[tokio::test]
async fn an_answer_the_agent_already_got_is_only_closed() {
    let (env, topic, thread) = started().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    assert_eq!(answer(&env, id, json!({"choice": "Yes"})).await.0, 200);
    env.idle(thread).await;
    common::wait_for("the echo", async || {
        let echoed: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'results' AND source_uuid IS NOT NULL").fetch_one(&env.state.pool).await.unwrap();
        echoed == 1
    })
    .await;
    // The server stopped between the delivery and the closing of the item.
    sqlx::query("UPDATE items SET state = 'selected', updated = (SELECT min(ts) FROM events WHERE kind = 'results') WHERE id = ?").bind(id).execute(&env.state.pool).await.unwrap();
    sweep(&env).await;
    closed(&env, id).await;
    assert_eq!(got(&env, "My answers in Nier:").len(), 1);
}

#[tokio::test]
async fn an_answer_older_than_the_last_message_goes_with_its_date() {
    let (env, topic, thread) = started().await;
    let old = question(&env, topic, thread, "Deploy?").await;
    sqlx::query("UPDATE items SET state = 'selected', choice = 'Yes', updated = ? WHERE id = ?").bind(LONG_AGO).bind(old).execute(&env.state.pool).await.unwrap();
    sweep(&env).await;
    closed(&env, old).await;
    let sent = got(&env, &format!("- Item #{old}: Yes"));
    assert!(sent.len() == 1 && sent[0].contains(&format!("- Item #{old}: Yes (answered on 09/09 at ")), "{sent:?}");
    env.idle(thread).await;
    let fresh = question(&env, topic, thread, "Publish?").await;
    answer(&env, fresh, json!({"choice": "No"})).await;
    let sent = got(&env, &format!("- Item #{fresh}: No"));
    assert!(sent.len() == 1 && !sent[0].contains("answered on"), "{sent:?}");
}

#[tokio::test]
async fn a_retried_message_carries_only_what_it_was_written_with_and_nothing_sent_since() {
    let (env, topic, thread) = started().await;
    let first = question(&env, topic, thread, "Deploy?").await;
    let second = question(&env, topic, thread, "Publish?").await;
    question(&env, topic, thread, "Merge?").await;
    env.engine.die("nier-1");
    env.engine.set_block_start(true);
    answer(&env, first, json!({"choice": "Yes"})).await;
    let (_, posted) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "go on"}))).await;
    let failed = env.events(thread).await.iter().rev().find(|e| e["kind"] == "user_text").unwrap()["id"].as_i64().unwrap();
    env.wait_delivery(thread, failed, "failed").await;
    assert_eq!(state_of(&env, first).await, "selected", "{posted}");
    env.engine.set_block_start(false);
    sweep(&env).await;
    closed(&env, first).await;
    env.idle(thread).await;
    env.engine.die(env.engine.names().iter().max().unwrap());
    env.engine.set_block_start(true);
    answer(&env, second, json!({"choice": "No"})).await;
    env.engine.set_block_start(false);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages/{failed}/retry"), None).await;
    assert_eq!(s, 200);
    env.wait_delivery(thread, failed, "delivered").await;
    assert_eq!(got(&env, &format!("- Item #{first}: Yes")).len(), 1, "not sent twice");
    let retried = got(&env, "go on");
    assert!(retried.len() == 1 && !retried[0].contains("My answers"), "{retried:?}");
    closed(&env, second).await;
    assert_eq!(got(&env, &format!("- Item #{second}: No")).len(), 1, "closed only once sent");
}
