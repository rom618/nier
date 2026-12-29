mod common;
use nier::db::items::NewItem;
use nier::services::items;
use serde_json::{Value, json};
use std::time::Duration;

const PAST_THE_WAIT: Duration = Duration::from_millis(2500);

async fn setup() -> (common::Env, i64, i64) {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    (env, t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn question(env: &common::Env, topic: i64, thread: i64, text: &str) -> i64 {
    let n = NewItem {
        kind: "question".into(),
        text: text.into(),
        short: text.into(),
        topic_id: Some(topic),
        thread_id: Some(thread),
        blocking: true,
        allow_other: true,
        choices_json: Some(json!([{"id": "Yes", "label": "Yes"}, {"id": "No", "label": "No"}]).to_string()),
        ..Default::default()
    };
    items::create(&env.state, n).await.unwrap().id
}

async fn answer(env: &common::Env, id: i64, body: Value) -> Value {
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(body)).await;
    assert_eq!(s, 200, "{v}");
    v
}

/// The messages given to the agent that carry answers.
fn sent_answers(env: &common::Env) -> Vec<String> {
    env.engine.sent("nier-1").into_iter().filter(|t| t.contains("My answers in Nier:")).collect()
}

async fn state_of(env: &common::Env, id: i64) -> String {
    nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap().state
}

#[tokio::test]
async fn ten_answers_in_a_row_reach_the_agent_in_one_message() {
    let (env, topic, thread) = setup().await;
    let mut ids = Vec::new();
    for n in 1..=10 {
        ids.push(question(&env, topic, thread, &format!("Question {n}?")).await);
    }
    for &id in &ids {
        answer(&env, id, json!({"choice": "Yes"})).await;
        if id != ids[9] {
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(sent_answers(&env).is_empty(), "an answer left alone");
        }
    }
    let sent = sent_answers(&env);
    assert_eq!(sent.len(), 1, "{sent:?}");
    for id in &ids {
        assert!(sent[0].contains(&format!("- Item #{id}: Yes")), "{}", sent[0]);
        assert_eq!(state_of(&env, *id).await, "closed");
    }
    tokio::time::sleep(PAST_THE_WAIT).await;
    assert_eq!(sent_answers(&env).len(), 1);
}

#[tokio::test]
async fn an_answer_with_nothing_else_open_is_sent_at_once() {
    let (env, topic, thread) = setup().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    answer(&env, id, json!({"choice": "Yes"})).await;
    assert_eq!(sent_answers(&env).len(), 1);
    assert_eq!(state_of(&env, id).await, "closed");
}

#[tokio::test]
async fn an_answer_waits_two_seconds_for_the_next_one_and_shows_as_given_meanwhile() {
    let (env, topic, thread) = setup().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    question(&env, topic, thread, "Publish?").await;
    let shown = answer(&env, id, json!({"choice": "Yes"})).await;
    assert_eq!((shown["state"].as_str(), shown["selected"]["choice"].as_str(), shown["closed"].is_null()), (Some("selected"), Some("Yes"), true), "{shown}");
    assert!(sent_answers(&env).is_empty());
    common::wait_for("the answer after the wait", async || state_of(&env, id).await == "closed").await;
    let sent = sent_answers(&env);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(&format!("- Item #{id}: Yes")));
    assert_eq!(state_of(&env, id).await, "closed");
}

#[tokio::test]
async fn an_extra_line_sends_the_waiting_answers_with_it_at_once() {
    let (env, topic, thread) = setup().await;
    let first = question(&env, topic, thread, "Deploy?").await;
    let second = question(&env, topic, thread, "Publish?").await;
    question(&env, topic, thread, "Merge?").await;
    answer(&env, first, json!({"choice": "Yes"})).await;
    answer(&env, second, json!({"choice": "No", "also": "and hurry"})).await;
    let sent = sent_answers(&env);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(&format!("- Item #{first}: Yes\n- Item #{second}: No\nAlso: and hurry")), "{}", sent[0]);
}

#[tokio::test]
async fn a_restart_during_the_wait_delivers_the_answer_once() {
    let (env, topic, thread) = setup().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    question(&env, topic, thread, "Publish?").await;
    answer(&env, id, json!({"choice": "Yes"})).await;
    // The stopped server's own wait never sends.
    env.state.lanes.answered((topic, Some(thread)));
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    nier::services::workers::sweep_once(&fresh, nier::db::now_ms() + 60_000).await;
    common::wait_for("the answer after the restart", async || state_of(&env, id).await == "closed").await;
    tokio::time::sleep(PAST_THE_WAIT).await;
    assert_eq!(sent_answers(&env).len(), 1);
}

#[tokio::test]
async fn a_message_typed_during_the_wait_carries_the_answers_once() {
    let (env, topic, thread) = setup().await;
    let id = question(&env, topic, thread, "Deploy?").await;
    question(&env, topic, thread, "Publish?").await;
    answer(&env, id, json!({"choice": "Yes"})).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "go on"}))).await;
    assert!(s.is_success(), "{v}");
    common::wait_for("the answer with the message", async || state_of(&env, id).await == "closed").await;
    tokio::time::sleep(PAST_THE_WAIT).await;
    let sent = sent_answers(&env);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with(&format!("go on\n\nMy answers in Nier:\n- Item #{id}: Yes")), "{}", sent[0]);
}

#[tokio::test]
async fn a_message_in_another_thread_leaves_a_waiting_answer_alone() {
    let (env, topic, thread) = setup().await;
    let other = nier::db::topics::insert_thread(&env.state.pool, topic, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap();
    let id = question(&env, topic, thread, "Deploy?").await;
    question(&env, topic, thread, "Publish?").await;
    answer(&env, id, json!({"choice": "Yes"})).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{}/messages", other.id), Some(json!({"text": "hello"}))).await;
    assert!(s.is_success(), "{v}");
    assert_eq!(state_of(&env, id).await, "selected");
}
