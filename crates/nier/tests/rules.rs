mod common;
use common::phone::{HOST, URL, phone, phone_env, send};
use nier::db::workers as workers_q;
use nier::services::rule_texts;
use serde_json::{Value, json};

async fn rules(env: &common::Env) -> Vec<Value> {
    let (status, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(status, 200, "{view}");
    view["rules"].as_array().unwrap().clone()
}

fn ids_of<'a>(rules: &'a [Value], kind: &str) -> Vec<&'a str> {
    rules.iter().filter(|r| r["kind"] == kind).map(|r| r["id"].as_str().unwrap()).collect()
}

fn rule<'a>(rules: &'a [Value], id: &str) -> &'a Value {
    rules.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no rule {id}: {rules:?}"))
}

async fn switch(env: &common::Env, id: &str, on: bool) -> u16 {
    env.call("PUT", &format!("/api/rules/{id}"), Some(json!({"on": on}))).await.0.as_u16()
}

/// The start message of a new conversation.
async fn started(env: &common::Env, topic: &str) -> String {
    let thread = env.new_thread(topic).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    env.engine.spec(&worker.tmux_name).unwrap().bootstrap.unwrap()
}

#[tokio::test]
async fn the_list_gives_each_rule_the_text_agents_are_sent() {
    let env = common::env().await;
    let thread = env.new_thread("recipes").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let topic = topics.as_array().unwrap().iter().find(|t| t["name"] == "recipes").unwrap()["id"].as_i64().unwrap();
    let (status, _) = env.call("PATCH", &format!("/api/topics/{topic}"), Some(json!({"notes": "# Grams, not cups\nAlways."}))).await;
    assert_eq!(status, 200);
    env.settle(thread).await;
    let rules = rules(&env).await;
    let own = rule(&rules, &format!("topic-{topic}"));
    assert_eq!((own["order"].as_u64(), own["from"].as_str(), own["title"].as_str()), (Some(1), Some("Topic recipes"), Some("Grams, not cups")));
    assert_eq!(ids_of(&rules, "needed"), ["order", "nier", "folders", "tasks", "list"]);
    assert_eq!(ids_of(&rules, "habit"), [rule_texts::QUESTIONS, rule_texts::SHOW_FIRST, rule_texts::QUIET_LIST, rule_texts::SHARED_BUILDS]);
    assert!(rules.iter().filter(|r| r["kind"] == "topic" || r["kind"] == "needed").all(|r| r["always"] == true && r["on"] == true), "{rules:?}");
    assert_eq!(ids_of(&rules, "coding"), ["plan-first", "own-files", "review", "ui-proof", "model-roles", "follow-plan", "batches"]);
    assert!(rules.iter().filter(|r| r["kind"] == "coding").all(|r| r["on"] == false), "{rules:?}");
    assert!(rules.iter().all(|r| r["bytes"].as_u64() == r["text"].as_str().map(|t| t.len() as u64)), "{rules:?}");
    let sent = started(&env, "soups").await;
    for id in [rule_texts::QUESTIONS, rule_texts::SHOW_FIRST, rule_texts::QUIET_LIST] {
        assert!(sent.contains(rule(&rules, id)["text"].as_str().unwrap()), "{id}");
    }
    let deferred = "They are deferred: load them with ToolSearch before first use.";
    assert!(sent.contains(deferred), "{sent}");
    let shown: Vec<&str> = rules.iter().filter(|r| r["text"].as_str().unwrap().contains(deferred)).map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(shown, ["nier"]);
}

#[tokio::test]
async fn a_box_changes_the_next_conversation_and_not_the_one_running() {
    let env = common::env().await;
    let before = started(&env, "garden").await;
    let habit = rule_texts::habits().iter().find(|r| r.id == rule_texts::QUESTIONS).unwrap().text;
    assert!(before.contains(habit));
    let running = env.engine.names();
    assert_eq!(switch(&env, rule_texts::QUESTIONS, false).await, 200);
    assert_eq!(env.engine.names(), running);
    assert_eq!(rule(&rules(&env).await, rule_texts::QUESTIONS)["on"], false);
    let off = started(&env, "shed").await;
    assert!(!off.contains(habit) && off.contains("A dismissed question means"), "{off}");
    assert_eq!(switch(&env, rule_texts::QUESTIONS, true).await, 200);
    assert!(started(&env, "pond").await.contains(habit));
}

#[tokio::test]
async fn what_nier_needs_has_no_box() {
    let env = common::env().await;
    for id in ["nier", "folders", "tasks", "list", "topic-1", "nothing"] {
        assert_eq!(switch(&env, id, false).await, 404, "{id}");
    }
}

#[tokio::test]
async fn a_paired_phone_reads_the_rules_and_cannot_change_them() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let headers = [("cookie", cookie.as_str()), ("host", HOST), ("origin", URL)];
    let (status, _, view) = send(&env, "GET", "/api/rules", None, &headers).await;
    assert_eq!(status, 200, "{view}");
    let (status, _, view) = send(&env, "PUT", "/api/rules/questions", Some(json!({"on": false})), &headers).await;
    assert_eq!((status.as_u16(), view["error"].as_str()), (403, Some("computer-only")));
    assert_eq!(rule(&rules(&env).await, rule_texts::QUESTIONS)["on"], true);
}

const CODING: &str = "## Coding rules the user chose";

fn text_of(id: &str) -> &'static str {
    rule_texts::coding().iter().find(|r| r.id == id).unwrap().text
}

async fn on(env: &common::Env) -> Vec<String> {
    rules(env).await.iter().filter(|r| r["kind"] == "coding" && r["on"] == true).map(|r| r["id"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn no_coding_rule_is_sent_before_the_person_chooses_it() {
    let env = common::env().await;
    let none = started(&env, "garden").await;
    assert!(!none.contains(CODING) && !none.contains(text_of("plan-first")), "{none}");
    assert_eq!(switch(&env, "plan-first", true).await, 200);
    assert_eq!(switch(&env, "own-files", true).await, 200);
    let chosen = started(&env, "shed").await;
    let section = &chosen[chosen.find(CODING).unwrap()..chosen.find("## Topic").unwrap()];
    assert!(section.contains(text_of("plan-first")) && section.contains("Put these in the brief of any agent you start"), "{section}");
    assert!(section.find(text_of("plan-first")) < section.find("Put these") && section.find("Put these") < section.find(text_of("own-files")), "{section}");
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (_, chat) = env.call("GET", "/api/chat", None).await;
    let thread = chat["thread_id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert!(!env.engine.spec(&worker.tmux_name).unwrap().bootstrap.unwrap().contains(CODING));
}

#[tokio::test]
async fn a_rule_goes_with_what_it_depends_on() {
    let env = common::env().await;
    assert_eq!(switch(&env, "follow-plan", true).await, 200);
    assert_eq!(on(&env).await, ["plan-first", "follow-plan"]);
    assert_eq!(switch(&env, "plan-first", false).await, 200);
    assert!(on(&env).await.is_empty());
}

#[tokio::test]
async fn a_rule_this_computer_cannot_follow_is_refused() {
    let env = common::env().await;
    let listed = rules(&env).await;
    assert_eq!(rule(&listed, "model-roles")["unavailable"]["tag"], "choose the models first");
    assert_eq!(rule(&listed, "ui-proof")["unavailable"]["tag"], "no pictures here");
    assert_eq!((switch(&env, "model-roles", true).await, switch(&env, "ui-proof", true).await), (400, 400));
    assert!(on(&env).await.is_empty());
    let pictures = common::env_with(|c| (c.capture, c.capture_here) = (true, true)).await;
    assert_eq!(switch(&pictures, "ui-proof", true).await, 200);
    assert_eq!(on(&pictures).await, ["ui-proof"]);
}

#[tokio::test]
async fn a_reworded_rule_keeps_the_accepted_text_until_the_person_takes_the_new_one() {
    let env = common::env().await;
    assert_eq!(switch(&env, "review", true).await, 200);
    nier::db::options::save(&env.state.pool, "rules", "review", None, Some("The wording of before.")).await.unwrap();
    let listed = rules(&env).await;
    assert_eq!(rule(&listed, "review")["text"], "The wording of before.");
    assert_eq!(rule(&listed, "review")["new_text"], text_of("review"));
    let sent = started(&env, "garden").await;
    assert!(sent.contains("The wording of before.") && !sent.contains(text_of("review")), "{sent}");
    assert_eq!(switch(&env, "review", true).await, 200);
    assert_eq!(rule(&rules(&env).await, "review")["new_text"], Value::Null);
}

async fn option(env: &common::Env, id: &str) -> Option<Value> {
    let (_, view) = env.call("GET", "/api/options", None).await;
    view["options"].as_array().unwrap().iter().find(|o| o["id"] == id).cloned()
}

async fn answer(env: &common::Env, id: &str, body: Value) {
    let (status, view) = env.call("PUT", &format!("/api/options/{id}"), Some(body)).await;
    assert_eq!(status, 200, "{view}");
}

#[tokio::test]
async fn the_coding_option_is_on_when_a_rule_is_and_unticking_it_turns_them_off() {
    let env = common::env().await;
    assert_eq!(option(&env, "coding").await.unwrap()["ticked"], false);
    answer(&env, "coding", json!({"ticked": true})).await;
    assert!(on(&env).await.is_empty(), "ticking alone chooses nothing");
    assert_eq!(switch(&env, "review", true).await, 200);
    assert_eq!(option(&env, "coding").await.unwrap()["ticked"], true);
    answer(&env, "coding", json!({"ticked": false})).await;
    assert!(on(&env).await.is_empty());
}

#[tokio::test]
async fn a_rule_that_came_with_an_update_is_asked_alone_to_who_uses_coding_rules() {
    let env = common::env().await;
    assert_eq!(switch(&env, "review", true).await, 200);
    let forget = "batches";
    sqlx::query("DELETE FROM options WHERE grp = 'rules' AND id = ?").bind(forget).execute(&env.state.pool).await.unwrap();
    let new = option(&env, "coding-batches").await.unwrap();
    assert_eq!((new["shown"].as_bool(), new["ticked"].as_bool(), new["default"].as_bool()), (Some(false), Some(false), Some(false)));
    assert!(option(&env, "coding-review").await.is_none());
    answer(&env, "coding", json!({"ticked": false})).await;
    assert!(option(&env, "coding-batches").await.is_none(), "someone who declined coding is not asked again");
    assert_eq!(switch(&env, "review", true).await, 200);
    sqlx::query("DELETE FROM options WHERE grp = 'rules' AND id = ?").bind(forget).execute(&env.state.pool).await.unwrap();
    answer(&env, "coding-batches", json!({"ticked": true})).await;
    assert_eq!(on(&env).await, ["review", "batches"]);
    assert!(option(&env, "coding-batches").await.is_none());
}
