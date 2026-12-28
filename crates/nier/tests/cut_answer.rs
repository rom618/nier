mod common;
use nier::engine::{EngineEventKind, STOP_CUT};
use nier::services::cut_answer::{self, CUT_PREFIX};
use nier::services::ports::WorkerControl;
use serde_json::{Value, json};

async fn send(env: &common::Env, thread: i64, text: &str) {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200, "{v}");
}

async fn warm_thread(env: &common::Env) -> (i64, String) {
    let thread = env.new_thread("job").await;
    send(env, thread, "hi").await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    env.engine.set_no_echo(true);
    (thread, name)
}

async fn cut(env: &common::Env, thread: i64, name: &str) -> i64 {
    env.engine.push(name, EngineEventKind::ToolCall { id: "t1".into(), name: "Read".into(), input: json!({}) });
    env.engine.push(name, EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "x".into(), is_error: false });
    env.engine.push(name, EngineEventKind::AssistantText { text: "API Error: Connection lost mid-response.".into(), message_id: None, stop_reason: Some(STOP_CUT.into()) });
    let shown = |e: &Value| e["body"]["text"].as_str().is_some_and(|t| t.starts_with("API Error"));
    common::wait_for("the cut answer stored and its turn closed", async || env.events(thread).await.iter().any(shown) && !env.state.turn_active(thread)).await;
    env.events(thread).await.iter().rfind(|e| shown(e)).unwrap()["id"].as_i64().unwrap()
}

async fn told(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with(CUT_PREFIX))).count()
}

#[tokio::test]
async fn an_agent_whose_answer_was_cut_is_told_once_to_carry_on() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let at = cut(&env, thread, &name).await;
    assert!(cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 1);
    let last = env.events(thread).await.into_iter().rfind(|e| e["kind"] == "user_text").unwrap();
    assert_eq!(last["from_app"]["kind"], "app");
    assert!(!cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 1);
}

#[tokio::test]
async fn a_message_of_the_person_after_the_cut_makes_it_needless() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let at = cut(&env, thread, &name).await;
    send(&env, thread, "go on").await;
    assert!(!cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 0);
}

#[tokio::test]
async fn after_three_tries_the_conversation_says_that_the_agent_stopped() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    for _ in 0..3 {
        let id = env.state.send_from_app(thread, &cut_answer::message()).await.unwrap().id;
        env.wait_delivery(thread, id, "delivered").await;
    }
    cut(&env, thread, &name).await;
    common::wait_for("the notice", async || env.events(thread).await.iter().any(|e| e["kind"] == "notice" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with("The connection failed 4 times")))).await;
    assert_eq!(told(&env, thread).await, 3);
}
