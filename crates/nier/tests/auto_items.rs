mod common;
use nier::engine::{Engine, EngineEventKind};
use nier::services::auto_items::PREFIX;
use serde_json::{Value, json};
use std::time::Duration;

const REPLY: &str = "It is fixed and tested.\n\nAre we ready to deploy to prod now? Yes or no.\nYou still have to warn Robin.";

async fn auto_env() -> common::Env {
    let env = common::env_with(|c| c.auto_items = true).await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    env
}

/// A thread whose worker took one message and has not answered it yet.
async fn busy(env: &common::Env, name: &str) -> (i64, String) {
    env.engine.set_silent(true);
    let t = env.new_thread(name).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "fix the export"}))).await;
    for _ in 0..400 {
        if let Some(r) = env.state.workers.get(t) {
            let worker = r.handle.name.clone();
            if env.engine.sent(&worker).iter().any(|s| s.contains("fix the export")) {
                return (t, worker);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the message never reached a worker");
}

fn end_turn(env: &common::Env, worker: &str, text: &str) {
    env.engine.push(worker, EngineEventKind::AssistantText { text: text.into(), message_id: Some("m-final".into()), stop_reason: Some("end_turn".into()) });
    env.engine.push(worker, EngineEventKind::TurnEnd);
}

fn classifiers(env: &common::Env) -> Vec<String> {
    let mut names: Vec<String> = env.engine.names().into_iter().filter(|n| n.starts_with(PREFIX)).collect();
    names.sort();
    names
}

async fn classifier(env: &common::Env, n: usize) -> String {
    for _ in 0..400 {
        if let Some(name) = classifiers(env).get(n - 1) {
            return name.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the reply was not classified {n} times");
}

fn haiku_says(env: &common::Env, worker: &str, answer: Value) {
    env.engine.push(worker, EngineEventKind::AssistantText { text: answer.to_string(), message_id: Some("h1".into()), stop_reason: Some("end_turn".into()) });
    env.engine.push(worker, EngineEventKind::TurnEnd);
}

async fn items(env: &common::Env, t: i64) -> Vec<Value> {
    let (_, list) = env.call("GET", "/api/items", None).await;
    list.as_array().unwrap().iter().filter(|i| i["thread_id"] == t).cloned().collect()
}

async fn wait_items(env: &common::Env, t: i64, n: usize) -> Vec<Value> {
    for _ in 0..400 {
        let list = items(env, t).await;
        if list.len() >= n {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("thread {t} never had {n} items: {:?}", items(env, t).await);
}

async fn first_try_refused(env: &common::Env) {
    for _ in 0..400 {
        if env.engine.refused_starts() > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the reply was never sent to a classifier");
}

/// The worker stops before its answer is applied to the items: the saved check goes away only after that.
async fn classifier_done(env: &common::Env, name: &str) {
    for _ in 0..400 {
        if !env.engine.live_names().await.contains(&name.to_string()) && nier::db::auto_item_checks::all(&env.state.pool).await.unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the reading of {name} never ended");
}

#[tokio::test]
async fn a_question_left_in_the_reply_becomes_an_item_an_action_does_not_and_the_answer_goes_to_the_session() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    let spec = env.engine.spec(&name).unwrap();
    assert_eq!((spec.model.as_str(), spec.ephemeral, spec.resume.is_none()), ("haiku", true, true));
    let prompt = spec.bootstrap.unwrap();
    assert!(prompt.starts_with(nier::engine::APP_LABEL), "the question is pasted, not typed");
    assert!(prompt.contains(REPLY) && prompt.contains("Open items of this conversation:\n(none)"), "{prompt}");
    haiku_says(
        &env,
        &name,
        json!({"items": [
            {"kind": "question", "text": "Deploy to prod now?", "quote": "Are we ready to deploy to prod now?", "answer": "yes_no", "choices": ["Yes", "No"]},
            {"kind": "todo", "text": "Warn Robin", "quote": "You still have to warn Robin."},
        ]}),
    );
    wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    let list = items(&env, t).await;
    assert_eq!(list.len(), 1, "the action stays in the reply");
    let final_event = env.events(t).await.into_iter().rev().find(|e| e["kind"] == "assistant_text").unwrap()["id"].clone();
    let q = list.iter().find(|i| i["kind"] == "question").unwrap();
    assert_eq!((q["text"].as_str(), q["blocking"].as_bool(), q["origin"].as_str()), (Some("Deploy to prod now?"), Some(true), Some("auto")));
    assert_eq!((q["body"].as_str(), &q["event_id"]), (Some("Are we ready to deploy to prod now?"), &final_event));
    assert_eq!(q["choices"], json!([{"id": "Yes", "label": "Yes"}, {"id": "No", "label": "No"}]));

    let id = q["id"].as_i64().unwrap();
    let before = env.engine.sent(&worker).len();
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "Yes"}))).await;
    assert_eq!(s, 200, "{v}");
    let sent = env.wait_sent(&worker, before + 1).await;
    assert!(sent.last().unwrap().contains(&format!("Item #{id}: Yes")), "{sent:?}");
}

#[tokio::test]
async fn the_text_of_an_item_is_never_cut() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    let long = format!("Are we ready to deploy {}?", "to prod now ".repeat(10).trim_end());
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": long, "quote": "Are we ready to deploy to prod now?", "answer": "open"}]}));
    let list = wait_items(&env, t, 1).await;
    assert_eq!(list[0]["text"].as_str(), Some(long.as_str()));
    assert_eq!(list[0]["short"].as_str(), Some(nier::services::items::short_of(&long).as_str()));
    assert!(long.chars().count() > 120);
}

#[tokio::test]
async fn a_yes_no_question_gets_two_buttons_and_other_and_a_badly_typed_one_is_dropped() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    haiku_says(
        &env,
        &name,
        json!({"items": [
            {"kind": "question", "text": "Deploy to prod now?", "quote": "Are we ready to deploy to prod now?", "answer": "yes_no", "choices": ["Yes", "No"]},
            {"kind": "question", "text": "When?", "quote": "Options: A) yes, B) no, C) tomorrow.", "answer": "options", "choices": ["Tomorrow"]},
            {"kind": "todo", "text": "Warn Robin", "quote": "You still have to warn Robin."},
        ]}),
    );
    let list = wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 1);
    let q = list.iter().find(|i| i["kind"] == "question").unwrap();
    assert_eq!(q["choices"].as_array().unwrap().len(), 2);
    assert_eq!(q["allow_other"], json!(true));
    assert!(list.iter().all(|i| i["text"] != "When?"));
}

#[tokio::test]
async fn what_an_open_item_already_covers_is_not_made_twice() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let open = nier::db::items::insert(
        &env.state.pool,
        &nier::db::items::NewItem { kind: "later".into(), text: "Deploy  to prod?".into(), short: "Deploy to prod?".into(), topic_id: Some(topic_id), thread_id: Some(t), ..Default::default() },
        1,
    )
    .await
    .unwrap();
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains(&format!("- #{} [later] Deploy  to prod?\n", open.id)), "the open items are listed for Haiku");
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "deploy to prod?", "quote": "Are we ready to deploy to prod now?", "answer": "open"}]}));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 1, "no second item");
}

#[tokio::test]
async fn an_open_item_of_another_thread_of_the_topic_covers_it_too() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let other = nier::db::topics::insert_thread(&env.state.pool, topic_id, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap();
    let open = nier::db::items::insert(
        &env.state.pool,
        &nier::db::items::NewItem { kind: "later".into(), text: "Deploy  to prod?".into(), short: "Deploy to prod?".into(), topic_id: Some(topic_id), thread_id: Some(other.id), ..Default::default() },
        nier::db::now_ms(),
    )
    .await
    .unwrap();
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains(&format!("- #{} [later] Deploy  to prod?\n", open.id)), "the topic's open items are listed for Haiku");
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "deploy to prod?", "quote": "Are we ready to deploy to prod now?", "answer": "open"}]}));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 0, "nothing new in this thread");
    assert_eq!(items(&env, other.id).await.len(), 1);
}

#[tokio::test]
async fn small_talk_a_pressed_button_chat_and_a_topic_turned_off_make_nothing() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, "With pleasure, have a good evening!");
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty());

    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "note it"}))).await;
    env.wait_sent(&worker, 3).await;
    env.engine.push(&worker, EngineEventKind::ToolCall { id: "c1".into(), name: "mcp__nier__signal".into(), input: json!({"verb": "todo-for-you", "text": "Warn Robin"}) });
    env.engine.push(&worker, EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "{\"shown\": true}".into(), is_error: false });
    end_turn(&env, &worker, "It is noted in your items. You still have to warn Robin.");

    let (s, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "off"}))).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["note"].as_str().unwrap().contains("/auto-items on"), "{v}");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 4).await;
    end_turn(&env, &worker, REPLY);

    let (_, chat) = nier::services::topics::chat(&env.state).await.unwrap();
    env.call("POST", &format!("/api/threads/{chat}/messages"), Some(json!({"text": "hello"}))).await;
    let chat_worker = loop {
        if let Some(r) = env.state.workers.get(chat) {
            break r.handle.name.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    env.wait_sent(&chat_worker, 2).await;
    end_turn(&env, &chat_worker, REPLY);

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(classifiers(&env).len(), 1, "only the small talk turn was classified");
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "on"}))).await;
    assert!(v["note"].as_str().unwrap().contains("/auto-items off"), "{v}");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "maybe"}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn an_announcement_the_classifier_finds_nothing_in_leaves_the_thread_on_your_turn() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, "So you meant the archive folder.\n\nI will show you its list before sorting, with what it has seen on the archive disk:\n- which files are there;\n- whether the copies can read them.");
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains("These are never items: announcements"));
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty());
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let thread = topics.as_array().unwrap().iter().flat_map(|x| x["threads"].as_array().unwrap().clone()).find(|x| x["id"] == t).unwrap();
    assert_eq!(thread["live"], "your_turn", "{thread}");
}

async fn worker_key_of_thread(env: &common::Env, thread: i64) -> String {
    let id = match nier::db::workers::live_for_thread(&env.state.pool, thread).await.unwrap() {
        Some(w) => w.id,
        None => match nier::db::workers::insert(&env.state.pool, thread, "claude-code", &format!("hash-{thread}"), nier::db::now_ms()).await.unwrap() {
            nier::db::workers::InsertOutcome::Inserted(id) => id,
            nier::db::workers::InsertOutcome::LiveWorkerExists => unreachable!(),
        },
    };
    nier::services::agent_keys::revoke_for_worker(&env.state.pool, id).await.unwrap();
    nier::services::agent_keys::create_for_worker(&env.state.pool, id).await.unwrap()
}

async fn add_item_as(env: &common::Env, key: &str, topic_name: &str) {
    let auth = format!("Bearer {key}");
    let body = json!({"topic": topic_name, "kind": "later", "text": "Warn Robin", "owner": "person"});
    let (s, v) = env.call_with("POST", "/api/agent/items", Some(body), &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn an_item_made_by_the_threads_own_worker_during_the_turn_stops_the_classifier() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let topic_name = nier::db::topics::get_topic(&env.state.pool, topic).await.unwrap().unwrap().name;
    let key = worker_key_of_thread(&env, t).await;
    add_item_as(&env, &key, &topic_name).await;
    let made = items(&env, t).await;
    assert_eq!(made.len(), 1, "the item carries the worker's thread");
    end_turn(&env, &worker, REPLY);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(classifiers(&env).is_empty(), "no classifier for a turn that already made an item");
}

#[tokio::test]
async fn an_item_made_by_another_thread_of_the_topic_during_the_turn_does_not_stop_the_classifier() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let topic_name = nier::db::topics::get_topic(&env.state.pool, topic).await.unwrap().unwrap().name;
    let other = nier::db::topics::insert_thread(&env.state.pool, topic, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap();
    let key = worker_key_of_thread(&env, other.id).await;
    add_item_as(&env, &key, &topic_name).await;
    assert_eq!(items(&env, other.id).await.len(), 1);
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "Deploy to prod now?", "quote": "Are we ready to deploy to prod now?", "answer": "yes_no", "choices": ["Yes", "No"]}]}));
    let list = wait_items(&env, t, 1).await;
    assert_eq!(list[0]["kind"], "question");
}

#[tokio::test]
async fn a_classifier_that_did_not_start_is_retried_once_and_makes_its_items_once() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 1000;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    first_try_refused(&env).await;
    assert!(classifiers(&env).is_empty() && items(&env, t).await.is_empty());
    env.engine.set_not_ready(false);
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "Deploy to prod now?", "quote": "Are we ready to deploy to prod now?", "answer": "open"}]}));
    wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((items(&env, t).await.len(), classifiers(&env).len()), (1, 1));
}

#[tokio::test]
async fn the_retry_does_nothing_when_the_person_wrote_meanwhile() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 1500;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    first_try_refused(&env).await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    nier::db::items::insert(&env.state.pool, &nier::db::items::NewItem { kind: "later".into(), text: "Something else".into(), short: "Something else".into(), topic_id: Some(topic), thread_id: Some(t), ..Default::default() }, nier::db::now_ms()).await.unwrap();
    env.engine.set_not_ready(false);
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(classifiers(&env).is_empty(), "an item made meanwhile stops the retry");
    assert_eq!(items(&env, t).await.len(), 1);
}

#[tokio::test]
async fn a_classifier_that_answers_too_slowly_times_out_in_the_answer_phase_and_a_start_failure_in_the_start_phase() {
    let env = auto_env().await;
    env.engine.set_silent(true);
    let e = nier::services::side::throwaway(&env.state, format!("{PREFIX}9-1"), "haiku", "q", Duration::from_millis(200)).await.unwrap_err();
    assert!(e.to_string().contains("answer phase"), "{e}");
    env.engine.set_not_ready(true);
    let e = nier::services::side::throwaway(&env.state, format!("{PREFIX}9-2"), "haiku", "q", Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(e, nier::error::ServiceError::Timeout(_)) && e.to_string().contains("did not start within 45 s"), "{e}");
}

#[tokio::test]
async fn the_retry_does_nothing_when_a_newer_reply_exists() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 1500;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    first_try_refused(&env).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 3).await;
    end_turn(&env, &worker, "Done, nothing else.");
    env.engine.set_not_ready(false);
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(items(&env, t).await.is_empty());
    assert!(classifiers(&env).len() <= 1, "only the newer reply may be classified, not the old one again");
}

const SURE: &str = "It is corrected and tested.\n\n**Do you want me to publish the page?** No rush.";

fn read_as(text: &str, choices: [&str; 2]) -> Value {
    json!({"items": [{"kind": "question", "text": text, "quote": "Do you want me to publish the page?", "answer": "yes_no", "choices": choices}]})
}

/// Three tries: a loaded machine can take the processor away from one of them.
async fn shown_within_two_seconds() -> (common::Env, i64, Value) {
    let mut took = Vec::new();
    for _ in 0..3 {
        let env = auto_env().await;
        let (t, worker) = busy(&env, "job").await;
        let ended = std::time::Instant::now();
        end_turn(&env, &worker, SURE);
        let shown = wait_items(&env, t, 1).await.remove(0);
        if ended.elapsed() < Duration::from_secs(2) {
            return (env, t, shown);
        }
        took.push(ended.elapsed());
    }
    panic!("shown after {took:?}");
}

#[tokio::test]
async fn a_sure_question_shows_within_two_seconds_and_the_models_reading_corrects_it_in_place() {
    let (env, t, shown) = shown_within_two_seconds().await;
    assert_eq!((shown["text"].as_str(), shown["origin"].as_str(), shown["blocking"].as_bool()), (Some("Do you want me to publish the page?"), Some("auto"), Some(true)));
    assert_eq!(shown["choices"], json!([{"id": "Yes", "label": "Yes"}, {"id": "No", "label": "No"}]));
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains("Open items of this conversation:\n(none)"), "the model reads the reply as if nothing was shown");
    haiku_says(&env, &name, read_as("Publish the corrected home page?", ["No (recommended)", "Yes"]));
    classifier_done(&env, &name).await;
    let list = items(&env, t).await;
    assert_eq!(list.len(), 1);
    assert_eq!((&list[0]["id"], list[0]["text"].as_str()), (&shown["id"], Some("Publish the corrected home page?")));
    assert_eq!(list[0]["choices"], shown["choices"], "the buttons do not move under the pointer");
}

#[tokio::test]
async fn a_sure_question_the_model_does_not_keep_stays() {
    for answered in [false, true] {
        let env = auto_env().await;
        let (t, worker) = busy(&env, "job").await;
        end_turn(&env, &worker, SURE);
        let id = wait_items(&env, t, 1).await[0]["id"].as_i64().unwrap();
        let name = classifier(&env, 1).await;
        if answered {
            let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "Yes"}))).await;
            assert_eq!(s, 200, "{v}");
        }
        haiku_says(&env, &name, json!({"items": []}));
        classifier_done(&env, &name).await;
        let row = nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap();
        let expected = if answered { ("closed", Some("person")) } else { ("open", None) };
        assert_eq!((row.state.as_str(), row.closed_by.as_deref()), expected);
    }
}

#[tokio::test]
async fn the_same_question_found_in_other_words_joins_the_shown_item_and_another_one_is_added() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, &format!("{SURE}\n\nIn short, do we publish this page? And do we keep the old images?"));
    let id = wait_items(&env, t, 1).await[0]["id"].clone();
    let name = classifier(&env, 1).await;
    haiku_says(
        &env,
        &name,
        json!({"items": [
            {"kind": "question", "text": "Publish the page?", "quote": "In short, do we publish this page?", "answer": "yes_no", "choices": ["Yes", "No"]},
            {"kind": "question", "text": "Keep the old images?", "quote": "And do we keep the old images?", "answer": "yes_no", "choices": ["Yes", "No"]},
        ]}),
    );
    classifier_done(&env, &name).await;
    let mut list = items(&env, t).await;
    list.sort_by_key(|i| i["id"].as_i64());
    assert_eq!(list.iter().map(|i| i["text"].as_str().unwrap()).collect::<Vec<_>>(), ["Publish the page?", "Keep the old images?"]);
    assert_eq!(list[0]["id"], id);
}

#[tokio::test]
async fn a_shown_question_the_model_reads_as_an_open_item_of_the_topic_is_withdrawn() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let open = nier::db::items::NewItem { kind: "later".into(), text: "Publish the page?".into(), short: "Publish the page?".into(), topic_id: Some(topic_id), thread_id: Some(t), ..Default::default() };
    let kept = nier::db::items::insert(&env.state.pool, &open, 1).await.unwrap();
    end_turn(&env, &worker, SURE);
    wait_items(&env, t, 2).await;
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, read_as("Publish the page?", ["Yes", "No"]));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.iter().map(|i| i["id"].as_i64().unwrap()).collect::<Vec<_>>(), [kept.id]);
}

#[tokio::test]
async fn a_thread_with_an_open_question_waits_for_the_model() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    nier::db::items::insert(
        &env.state.pool,
        &nier::db::items::NewItem { kind: "question".into(), text: "Put the page online?".into(), short: "Put the page online?".into(), topic_id: Some(topic_id), thread_id: Some(t), ..Default::default() },
        1,
    )
    .await
    .unwrap();
    end_turn(&env, &worker, SURE);
    let name = classifier(&env, 1).await;
    assert_eq!(items(&env, t).await.len(), 1, "only the model tells a repeated question");
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 1);
}

fn spares(env: &common::Env) -> Vec<String> {
    env.engine.names().into_iter().filter(|n| n.starts_with(nier::services::side::SPARE_PREFIX)).collect()
}

async fn spare_env(spare_ms: u64) -> common::Env {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.spare_ms = spare_ms;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    env
}

async fn first_spare(env: &common::Env, worker: &str) -> String {
    end_turn(env, worker, "With pleasure.");
    let name = classifier(env, 1).await;
    haiku_says(env, &name, json!({"items": []}));
    for _ in 0..400 {
        if let Some(spare) = spares(env).pop() {
            return spare;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no spare worker was started");
}

#[tokio::test]
async fn the_next_reply_is_read_by_the_worker_started_ahead() {
    let env = spare_env(60_000).await;
    let (t, worker) = busy(&env, "job").await;
    let spare = first_spare(&env, &worker).await;
    assert!(env.engine.spec(&spare).unwrap().bootstrap.is_none() && env.engine.sent(&spare).is_empty(), "it waits without a question: no model use");
    tokio::time::sleep(Duration::from_millis(50)).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 3).await;
    end_turn(&env, &worker, REPLY);
    let sent = env.wait_sent(&spare, 1).await;
    assert!(sent[0].contains(REPLY), "{sent:?}");
    haiku_says(&env, &spare, json!({"items": [{"kind": "question", "text": "Deploy?", "quote": "Are we ready to deploy to prod now?", "answer": "open"}]}));
    wait_items(&env, t, 1).await;
    classifier_done(&env, &spare).await;
    assert_eq!(classifiers(&env).len(), 1, "no worker of its own for the second reply");
}

#[tokio::test]
async fn a_worker_started_ahead_and_not_used_is_stopped() {
    let env = spare_env(200).await;
    let (_, worker) = busy(&env, "job").await;
    let spare = first_spare(&env, &worker).await;
    classifier_done(&env, &spare).await;
    assert_eq!(spares(&env), [spare], "and none replaces it");
    assert!(env.engine.sent(&spares(&env)[0]).is_empty());
}

/// Language cases: a classifier that first answers in French to an English reply.
#[tokio::test]
async fn a_question_in_another_language_is_asked_again_and_the_second_answer_makes_the_item() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let answer = |text: &str, choices: [&str; 2]| json!({"items": [{"kind": "question", "text": text, "quote": "Are we ready to deploy to prod now?", "answer": "yes_no", "choices": choices}]});
    let first = classifier(&env, 1).await;
    haiku_says(&env, &first, answer("Veux-tu que je le déploie sur le serveur ?", ["Oui", "Non"]));
    let second = classifier(&env, 2).await;
    let prompt = env.engine.spec(&second).unwrap().bootstrap.unwrap();
    assert!(prompt.contains("was not written in English"), "{prompt}");
    haiku_says(&env, &second, answer("Deploy to prod now?", ["Yes", "No"]));
    let list = wait_items(&env, t, 1).await;
    classifier_done(&env, &second).await;
    assert_eq!((list.len(), list[0]["text"].as_str()), (1, Some("Deploy to prod now?")));
}

#[tokio::test]
async fn automatic_items_switched_off_in_the_options_check_no_reply() {
    let env = auto_env().await;
    let put = async |ticked: bool| env.call("PUT", "/api/options/auto-items", Some(json!({"ticked": ticked}))).await.0.as_u16();
    assert_eq!(put(false).await, 200);
    let (t, worker) = busy(&env, "job").await;
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items"}))).await;
    assert!(v["note"].as_str().unwrap().contains("switched off in Settings"), "{v}");
    end_turn(&env, &worker, REPLY);
    env.settle(t).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(classifiers(&env), Vec::<String>::new());

    assert_eq!(put(true).await, 200);
    let (_, sent) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "fix the export"}))).await;
    env.wait_delivery(t, sent["event_id"].as_i64().unwrap(), "delivered").await;
    end_turn(&env, &worker, REPLY);
    classifier(&env, 1).await;
}

const PUBLISHED: &str = "Should version 0.2.0 be published on GitHub?";
const MERGED: &str = "Should the build image (merge request 1) be merged?";

async fn asked_before(env: &common::Env, t: i64, text: &str) -> i64 {
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let n = nier::db::items::NewItem { kind: "question".into(), text: text.into(), short: text.into(), topic_id: Some(topic_id), thread_id: Some(t), blocking: true, ..Default::default() };
    nier::db::items::insert(&env.state.pool, &n, 1).await.unwrap().id
}

async fn answer_yes(env: &common::Env, id: i64) {
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "Yes"}))).await;
    assert_eq!(s, 200, "{v}");
}

fn repeats(question: &str) -> Value {
    json!({"items": [{"kind": "question", "text": question, "quote": question, "answer": "yes_no", "choices": ["Yes", "No"]}]})
}

#[tokio::test]
async fn a_question_just_answered_is_not_asked_again() {
    let env = auto_env().await;
    env.engine.set_silent(true);
    let t = env.new_thread("job").await;
    let published = asked_before(&env, t, PUBLISHED).await;
    let merged = asked_before(&env, t, MERGED).await;
    answer_yes(&env, published).await;
    answer_yes(&env, merged).await;
    let worker = env.state.workers.get(t).unwrap().handle.name.clone();
    end_turn(&env, &worker, "Still open:\n\nShould 0.2.0 be published on GitHub?\nShould the merge request be merged?");
    let name = classifier(&env, 1).await;
    let prompt = env.engine.spec(&name).unwrap().bootstrap.unwrap();
    assert!(prompt.contains(&format!("- #{merged} [question, just answered] {MERGED}\n")), "{prompt}");
    haiku_says(&env, &name, repeats("Should 0.2.0 be published on GitHub?"));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty(), "{:?}", items(&env, t).await);
}

#[tokio::test]
async fn a_question_answered_while_the_reply_is_read_is_not_asked_again() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let published = asked_before(&env, t, PUBLISHED).await;
    end_turn(&env, &worker, "Should 0.2.0 be published on GitHub?");
    let name = classifier(&env, 1).await;
    answer_yes(&env, published).await;
    haiku_says(&env, &name, repeats("Should 0.2.0 be published on GitHub?"));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty(), "{:?}", items(&env, t).await);
}

#[tokio::test]
async fn a_sure_question_just_answered_is_not_shown_at_once() {
    let env = auto_env().await;
    env.engine.set_silent(true);
    let t = env.new_thread("job").await;
    let id = asked_before(&env, t, "Do you want me to publish the page?").await;
    answer_yes(&env, id).await;
    let worker = env.state.workers.get(t).unwrap().handle.name.clone();
    end_turn(&env, &worker, SURE);
    let name = classifier(&env, 1).await;
    assert!(items(&env, t).await.is_empty(), "{:?}", items(&env, t).await);
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty());
}

#[tokio::test]
async fn a_question_answered_before_the_turn_may_be_asked_again() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let id = asked_before(&env, t, PUBLISHED).await;
    nier::db::items::close(&env.state.pool, id, "answered", false, nier::db::items::By::Person, 1).await.unwrap();
    end_turn(&env, &worker, PUBLISHED);
    let name = classifier(&env, 1).await;
    assert!(!env.engine.spec(&name).unwrap().bootstrap.unwrap().contains("just answered"));
    haiku_says(&env, &name, repeats(PUBLISHED));
    assert_eq!(wait_items(&env, t, 1).await[0]["text"].as_str(), Some(PUBLISHED));
}
