mod common;
use nier::db::workers as workers_q;
use nier::engine::{Engine, EngineEventKind};
use nier::engine::claude_code::tmux::{FakeTmux, shell_quote};
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine, confine};
use nier::engine::claude_code::winsettings::rule_path;
use nier::services::bootstrap::layout_paragraph;
use nier::services::buttons;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

async fn chat(env: &common::Env) -> (i64, i64) {
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (s, v) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 200, "{v}");
    (v["topic_id"].as_i64().unwrap(), v["thread_id"].as_i64().unwrap())
}

async fn warm(env: &common::Env, thread: i64) {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
}

async fn press(env: &common::Env, thread: i64, data: Value) -> Result<Value, nier::error::ServiceError> {
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    buttons::press(&env.state, &worker, "propose-route", "This goes to the right place", Some(data)).await
}

async fn items(env: &common::Env) -> Vec<Value> {
    env.call("GET", "/api/items?all=true", None).await.1.as_array().unwrap().clone()
}

#[tokio::test]
async fn get_chat_reads_only_and_the_startup_makes_it() {
    let env = common::env().await;
    let (s, _) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 404);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert!(list.as_array().unwrap().is_empty(), "a GET created nothing: {list}");
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (s, v) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 200, "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list.as_array().unwrap().iter().filter(|t| t["kind"] == "chat").count(), 1);
}

#[tokio::test]
async fn chat_topic_is_made_once_and_never_gets_a_slot() {
    let env = common::env().await;
    let (a, thread) = chat(&env).await;
    let (b, _) = chat(&env).await;
    assert_eq!(a, b);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let chats: Vec<&Value> = list.as_array().unwrap().iter().filter(|t| t["kind"] == "chat").collect();
    assert_eq!(chats.len(), 1);
    warm(&env, thread).await;
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert!(!slots.to_string().contains(&format!("{a}")) || slots["slots"].as_array().unwrap().iter().all(|s| s != &json!(a)), "{slots}");
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "second chat", "kind": "chat"}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn chat_worker_knows_the_active_topics_and_the_routing_rule() {
    let env = common::env().await;
    env.new_thread("photos").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let boot = env.engine.spec(&env.engine.names()[0]).unwrap().bootstrap.unwrap();
    assert!(boot.contains("propose-route") && boot.contains("photos"), "{boot}");
    assert!(!boot.contains("#1 Chat"));
    assert!(boot.contains("do it here with that skill and send no route card") && boot.contains("try the skill first"), "{boot}");
    assert!(boot.contains("cleared after an hour of quiet") && boot.contains("history_search"), "{boot}");
    assert!(boot.contains("never call mcp__nier__message_topic") && !boot.contains("send its agent a message"), "{boot}");
}

#[tokio::test]
async fn uc_chat_12_chat_is_held_to_its_folders() {
    let env = common::env_with(|c| c.chat_denied_tools = vec!["mcp__helpers__spawn".into()]).await;
    let thread = env.new_thread("photos").await;
    warm(&env, thread).await;
    let (_, chat_thread) = chat(&env).await;
    warm(&env, chat_thread).await;
    let photos = env.topic_folder("photos").await;
    let specs: Vec<_> = env.engine.names().iter().map(|name| env.engine.spec(name).unwrap()).collect();
    let (mut topic, mut held): (Vec<_>, Vec<_>) = specs.into_iter().partition(|spec| spec.cwd == photos);
    let (topic, held) = (topic.remove(0), held.remove(0));
    let repos = env.state.config.repos_dir.clone();
    assert!(topic.confine.is_none() && topic.extra_dirs.contains(&repos));
    let (boot, chat_boot) = (topic.bootstrap.unwrap(), held.bootstrap.unwrap());
    let layout = layout_paragraph(&topic.cwd.to_string_lossy(), &topic.extra_dirs[0].to_string_lossy(), &repos.to_string_lossy());
    assert!(boot.contains(&layout), "{boot}");
    for word in ["git clone", "worktree add", "commit and push", &*repos.to_string_lossy()] {
        assert!(!chat_boot.contains(word), "{word}: {chat_boot}");
    }
    assert!(chat_boot.contains("propose a card at once"), "{chat_boot}");
    assert_eq!(held.extra_dirs.len(), 1, "no shared repositories");
    let rules = held.confine.unwrap();
    let edit = |dir: &std::path::Path| format!("Edit({}/**)", rule_path(&dir.to_string_lossy()));
    for rule in ["Agent", "Workflow", "mcp__nier__capture", "mcp__helpers__spawn", "Bash(git commit *)", "Bash(git -C * push)", "PowerShell(cargo test *)", &edit(&repos), &edit(&topic.cwd), &edit(&topic.extra_dirs[0])] {
        assert!(rules.iter().any(|r| r == rule), "{rule}: {rules:?}");
    }
    assert!(!rules.contains(&edit(&held.cwd)) && !rules.contains(&edit(&held.extra_dirs[0])));
    let written = confine::apply(r#"{"permissions":{"deny":["Read(//s)"]}}"#.into(), Some(&rules[..1])).unwrap();
    assert_eq!(written, r#"{"permissions":{"deny":["Read(//s)","Agent"],"blockWritesOutsideWorkingDirectories":true}}"#);
}

async fn new_area(env: &common::Env, name: &str, threads: &[&str]) -> (i64, Vec<i64>) {
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "area"}))).await;
    let topic = area["id"].as_i64().unwrap();
    let mut ids = vec![area["threads"][0]["id"].as_i64().unwrap()];
    for title in threads {
        let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": title, "kind": "task", "parent_topic": topic}))).await;
        assert_eq!(s, 200, "{v}");
        ids.push(v["threads"].as_array().unwrap().iter().find(|t| t["title"] == *title).unwrap()["id"].as_i64().unwrap());
    }
    (topic, ids)
}

async fn said(env: &common::Env, thread: i64, ts: i64) {
    let line = nier::services::conversation::Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": "note"}), internal: false, source_uuid: None, ts: Some(ts) };
    nier::services::conversation::append(&env.state, line).await.unwrap();
}

async fn sql(env: &common::Env, query: &'static str, id: i64) {
    sqlx::query(query).bind(id).execute(&env.state.pool).await.unwrap();
}

#[tokio::test]
async fn chat_topic_lines_name_recent_threads_without_a_goal_and_say_where_each_stands() {
    let env = common::env().await;
    let (garden, beds) = new_area(&env, "garden", &["beds", "seeds", "shed", "fence", "compost"]).await;
    for (thread, ts) in beds.iter().zip([9_000, 1_000, 4_000, 3_000, 2_000, 5_000]) {
        said(&env, *thread, ts).await;
    }
    sql(&env, "UPDATE threads SET archived = 1 WHERE id = ?", beds[5]).await;
    let (photos, albums) = new_area(&env, "photos", &["albums"]).await;
    nier::services::topics::set_info(&env.state, photos, nier::services::topics::InfoPatch { goal: Some("family pictures".into()), ..Default::default() }).await.unwrap();
    sql(&env, "INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)", albums[1]).await;
    let (bakery, ovens) = new_area(&env, "bakery", &[]).await;
    warm(&env, ovens[0]).await;
    env.idle(ovens[0]).await;
    env.state.workers.get(ovens[0]).unwrap().status_for_tests().working = true;
    let (diary, _) = new_area(&env, "diary", &["surprise party"]).await;
    sql(&env, "UPDATE topics SET private = 1 WHERE id = ?", diary).await;

    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let boot = env.engine.spec(&worker.tmux_name).unwrap().bootstrap.unwrap();
    for line in [
        format!("- #{garden} garden (threads: seeds; shed; fence) [quiet]\n"),
        format!("- #{photos} photos: family pictures [waiting for you]\n"),
        format!("- #{bakery} bakery [working]\n"),
        format!("- #{diary} diary\n"),
    ] {
        assert!(boot.contains(&line), "{line} missing in {boot}");
    }
    assert!(!boot.contains("surprise party"), "{boot}");
}

#[tokio::test]
async fn propose_route_from_another_topic_is_refused() {
    let env = common::env().await;
    let t = env.new_thread("work").await;
    warm(&env, t).await;
    let err = press(&env, t, json!({"new_topic": "x", "text": "hello"})).await.unwrap_err();
    assert!(err.to_string().contains("propose-route is for the Chat conversation"), "{err}");
    assert!(items(&env).await.is_empty());
}

#[tokio::test]
async fn propose_route_needs_exactly_one_target_and_a_message() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    assert!(press(&env, thread, json!({"text": "hello"})).await.is_err());
    assert!(press(&env, thread, json!({"text": "hello", "topic_id": 1, "new_topic": "y"})).await.is_err());
    assert!(press(&env, thread, json!({"topic_id": 1})).await.is_err());
    assert!(press(&env, thread, json!({"text": "hello", "topic_id": 999})).await.is_err());
}

#[tokio::test]
async fn send_creates_a_new_topic_and_delivers_the_text() {
    let env = common::env().await;
    let (chat_topic, thread) = chat(&env).await;
    warm(&env, thread).await;
    let out = press(&env, thread, json!({"new_topic": "e2e-route", "text": "import the new volumes"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!((card["kind"].as_str(), card["blocking"].as_bool(), card["topic_id"].as_i64()), (Some("route"), Some(false), Some(chat_topic)));
    assert_eq!(card["body"], "import the new volumes");
    assert_eq!(card["choices"][0]["label"], "Create e2e-route and send");
    assert_eq!(card["choices"][1], json!({"id": "dismiss", "label": "Not now"}));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "e2e-route"), "nothing exists before the click");
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["state"].as_str(), v["result"]["created"].as_bool(), v["result"]["name"].as_str()), (Some("closed"), Some(true), Some("e2e-route")));
    assert_eq!(v["closed"]["line"], "sent to e2e-route");
    let new_thread = v["result"]["thread_id"].as_i64().unwrap();
    env.wait_events(new_thread, 2).await;
    let events = env.events(new_thread).await;
    let message = events.iter().find(|e| e["kind"] == "user_text").unwrap();
    assert_eq!(message["body"]["text"], "import the new volumes");
    let worker = env.engine.names().into_iter().find(|n| env.engine.sent(n).iter().any(|t| t.contains("import the new volumes"))).unwrap();
    assert_eq!(env.engine.sent(&worker).last().unwrap(), &nier::engine::from_app("import the new volumes"));
    assert_eq!(events.iter().filter(|e| e["kind"] == "user_text").count(), 1, "the labelled echo is claimed, not shown twice");
}

#[tokio::test]
async fn nothing_reaches_an_existing_topic_before_the_click() {
    let env = common::env().await;
    let target = env.new_thread("photos").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let photos = topics.as_array().unwrap().iter().find(|t| t["name"] == "photos").unwrap()["id"].as_i64().unwrap();
    let out = press(&env, thread, json!({"topic_id": photos, "text": "add the volume"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(env.events(target).await.is_empty());
    assert_eq!(env.engine.names().len(), 1);
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["choices"][0]["label"], "Send to photos");
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["result"]["created"], false);
    env.wait_events(target, 2).await;
    assert_eq!(env.events(target).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "add the volume");
}

async fn route_to(env: &common::Env, chat_thread: i64, topic: i64, text: &str) -> Value {
    let item = press(env, chat_thread, json!({"topic_id": topic, "text": text})).await.unwrap()["item_id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 200, "{v}");
    v
}

#[tokio::test]
async fn a_route_card_goes_to_the_last_active_thread_of_the_topic() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "photos", "kind": "area"}))).await;
    let (topic, oldest) = (area["id"].as_i64().unwrap(), area["threads"][0]["id"].as_i64().unwrap());
    let (s, grown) = env.call("POST", "/api/topics", Some(json!({"name": "albums", "kind": "task", "parent_topic": topic}))).await;
    assert_eq!(s, 200, "{grown}");
    let latest = grown["threads"].as_array().unwrap().iter().filter_map(|t| t["id"].as_i64()).find(|id| *id != oldest).unwrap();
    warm(&env, oldest).await;
    warm(&env, latest).await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let v = route_to(&env, thread, topic, "sort the albums").await;
    assert_eq!(v["result"]["thread_id"].as_i64(), Some(latest), "{v}");
    env.settle(latest).await;
    let (status, v) = env.call("POST", &format!("/api/threads/{latest}/pause"), None).await;
    assert_eq!(status, 200, "{v}");
    let v = route_to(&env, thread, topic, "label the albums").await;
    assert_eq!(v["result"]["thread_id"].as_i64(), Some(oldest), "a paused thread is skipped: {v}");
}

#[tokio::test]
async fn dismiss_sends_nothing() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let out = press(&env, thread, json!({"new_topic": "never-made", "text": "x"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "dismiss"}))).await;
    assert_eq!((s.as_u16(), v["state"].as_str(), v["closed"]["line"].as_str()), (200, Some("closed"), Some("not sent")));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "never-made"));
    assert_eq!(env.engine.names().len(), 1);
    let (s, _) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn a_route_card_names_a_similar_topic_and_can_go_there_edited_or_elsewhere() {
    let env = common::env().await;
    let website_thread = env.new_thread("website-pages").await;
    let photos_thread = env.new_thread("photos").await;
    let (chat_topic, thread) = chat(&env).await;
    warm(&env, thread).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let id_of = |name: &str| topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["id"].as_i64().unwrap();
    let (website, photos) = (id_of("website-pages"), id_of("photos"));

    let out = press(&env, thread, json!({"new_topic": "website-page", "text": "fix the footer"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["similar"], json!({"topic_id": website, "name": "website-pages"}));
    let answer = format!("/api/items/{item}/answer");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": website, "text": "  "}))).await;
    assert_eq!(s, 400, "an emptied message is not sent");
    let (s, v) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": website, "text": "fix the footer, please"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["result"]["created"].as_bool(), v["result"]["name"].as_str()), (Some(false), Some("website-pages")));
    env.wait_events(website_thread, 2).await;
    assert_eq!(env.events(website_thread).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "fix the footer, please");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "website-page"), "no near-duplicate topic was made");

    let out = press(&env, thread, json!({"new_topic": "garden", "text": "plant the tomatoes"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert!(card["similar"].is_null(), "{card}");
    let answer = format!("/api/items/{item}/answer");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": chat_topic}))).await;
    assert_eq!(s, 400, "Chat is not a route target");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": 9999}))).await;
    assert_eq!(s, 409);
    let (s, v) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": photos}))).await;
    assert_eq!((s.as_u16(), v["result"]["name"].as_str()), (200, Some("photos")), "{v}");
    env.wait_events(photos_thread, 2).await;
    assert_eq!(env.events(photos_thread).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "plant the tomatoes");
}

#[tokio::test]
async fn a_proposed_topic_names_a_similar_active_topic() {
    let env = common::env().await;
    let thread = env.new_thread("server").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let server = topics[0]["id"].as_i64().unwrap();
    nier::services::topics::set_info(&env.state, server, nier::services::topics::InfoPatch { goal: Some("nightly restic backup of the server".into()), ..Default::default() }).await.unwrap();
    warm(&env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let out = buttons::press(&env.state, &worker, "propose-topic", "The restic backup deserves its own topic", Some(json!({"name": "restic-nightly"}))).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["similar"], json!({"topic_id": server, "name": "server"}));
    let out = buttons::press(&env.state, &worker, "propose-topic", "A place for the garden", Some(json!({"name": "garden"}))).await.unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == out["item_id"]).unwrap();
    assert!(card["similar"].is_null(), "{card}");
}

#[tokio::test]
async fn a_route_card_is_the_same_only_with_the_same_message_and_target() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let a = press(&env, thread, json!({"new_topic": "garden", "text": "plant the tomatoes"})).await.unwrap()["item_id"].as_i64().unwrap();
    let again = press(&env, thread, json!({"new_topic": "garden", "text": "Plant  the tomatoes "})).await.unwrap();
    assert_eq!((again["item_id"].as_i64(), again["existing"].as_bool()), (Some(a), Some(true)));
    let other_text = press(&env, thread, json!({"new_topic": "garden", "text": "water the roses"})).await.unwrap()["item_id"].as_i64().unwrap();
    let other_target = press(&env, thread, json!({"new_topic": "orchard", "text": "plant the tomatoes"})).await.unwrap()["item_id"].as_i64().unwrap();
    assert!(other_text != a && other_target != a && other_text != other_target);
}

async fn worker_key(env: &common::Env, thread: i64, id: i64) -> String {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, 'fake', ?, ?, 'warm', 1, 1)")
        .bind(id)
        .bind(thread)
        .bind(format!("nier-{id}"))
        .bind(format!("hash-{id}"))
        .execute(&env.state.pool)
        .await
        .unwrap();
    nier::services::agent_keys::create_for_worker(&env.state.pool, id).await.unwrap()
}

async fn agent(env: &common::Env, key: &str, path: &str, body: Value) -> (u16, Value) {
    let auth = format!("Bearer {key}");
    let (s, v) = env.call_with("POST", path, Some(body), &[("authorization", auth.as_str())]).await;
    (s.as_u16(), v)
}

fn refused((status, v): (u16, Value)) {
    assert_eq!(status, 403, "{v}");
    assert!(v["error"].as_str().unwrap().contains("propose-route"), "{v}");
}

#[tokio::test]
async fn chat_gives_no_agent_todo_to_another_topic() {
    let env = common::env().await;
    let photos = env.new_thread("photos").await;
    env.new_thread("garden").await;
    let (chat_topic, chat_thread) = chat(&env).await;
    let (from_chat, from_photos) = (worker_key(&env, chat_thread, 91).await, worker_key(&env, photos, 92).await);
    let todo = |topic: &str, text: &str, owner: &str| json!({"topic": topic, "kind": "later", "text": text, "owner": owner});

    refused(agent(&env, &from_chat, "/api/agent/items", todo("garden", "water the roses", "agent")).await);
    let mut dry = todo("garden", "water the roses", "agent");
    dry["dry_run"] = json!(true);
    dry["not_before"] = json!("2030-01-01");
    refused(agent(&env, &from_chat, "/api/agent/items", dry).await);
    assert!(items(&env).await.is_empty());

    let (s, own) = agent(&env, &from_chat, "/api/agent/items", todo(&chat_topic.to_string(), "read the list", "agent")).await;
    assert_eq!(s, 200, "{own}");
    let own = own["item"]["id"].as_i64().unwrap();
    refused(agent(&env, &from_chat, &format!("/api/agent/items/{own}/update"), json!({"topic": "garden"})).await);

    let (s, person) = agent(&env, &from_chat, "/api/agent/items", todo("garden", "buy seeds", "person")).await;
    assert_eq!(s, 200, "a to-do of the user still goes anywhere: {person}");
    let person = person["item"]["id"].as_i64().unwrap();
    refused(agent(&env, &from_chat, &format!("/api/agent/items/{person}/owner"), json!({"owner": "agent"})).await);
    let (s, v) = agent(&env, &from_chat, &format!("/api/agent/items/{person}/update"), json!({"topic": "photos"})).await;
    assert_eq!(s, 200, "{v}");

    let (s, v) = agent(&env, &from_photos, "/api/agent/items", todo("garden", "sort the albums", "agent")).await;
    assert_eq!(s, 200, "a topic still hands work to another: {v}");
    let moved = v["item"]["id"].as_i64().unwrap();
    let (s, v) = agent(&env, &from_photos, &format!("/api/agent/items/{moved}/update"), json!({"topic": "photos"})).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn chat_leaves_the_agent_todos_of_other_topics_as_they_are() {
    let env = common::env().await;
    let photos = env.new_thread("photos").await;
    env.new_thread("garden").await;
    let (chat_topic, chat_thread) = chat(&env).await;
    let (from_chat, from_photos) = (worker_key(&env, chat_thread, 91).await, worker_key(&env, photos, 92).await);
    let todo = |topic: &str, text: &str| json!({"topic": topic, "kind": "later", "text": text, "owner": "agent"});
    let (s, v) = agent(&env, &from_photos, "/api/agent/items", todo("garden", "water the roses")).await;
    assert_eq!(s, 200, "{v}");
    let there = v["item"]["id"].as_i64().unwrap();
    let update = format!("/api/agent/items/{there}/update");

    for change in [json!({"text": "water the tulips"}), json!({"not_before": "2027-01-05"}), json!({"not_before": "2027-01-05", "dry_run": true}), json!({"topic": chat_topic.to_string()})] {
        refused(agent(&env, &from_chat, &update, change).await);
    }
    let (s, v) = agent(&env, &from_chat, &format!("/api/agent/items/{there}/close"), json!({})).await;
    assert_eq!(s, 200, "closing stays a short action of Chat: {v}");
    refused(agent(&env, &from_chat, &format!("/api/agent/items/{there}/reopen"), json!({})).await);
    let (s, v) = agent(&env, &from_photos, &format!("/api/agent/items/{there}/reopen"), json!({})).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = agent(&env, &from_photos, &update, json!({"not_before": "2027-01-05"})).await;
    assert_eq!(s, 200, "a topic still dates it: {v}");

    let (s, v) = agent(&env, &from_chat, "/api/agent/items", todo(&chat_topic.to_string(), "read the list")).await;
    assert_eq!(s, 200, "{v}");
    let own = v["item"]["id"].as_i64().unwrap();
    for (path, body) in [("update", json!({"text": "read the whole list", "not_before": "2027-01-05"})), ("close", json!({})), ("reopen", json!({}))] {
        let (s, v) = agent(&env, &from_chat, &format!("/api/agent/items/{own}/{path}"), body).await;
        assert_eq!(s, 200, "{path}: {v}");
    }
}

const HOUR_MS: i64 = 3_600_000;

async fn quiet_chat() -> (common::Env, i64) {
    let env = common::env_with(|c| c.idle_swap_secs = 1_000_000).await;
    let (_, thread) = chat(&env).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "remember the zebrafish"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    (env, thread)
}

fn clears(events: &[Value]) -> Vec<Value> {
    events.iter().filter(|e| e["kind"] == "marker" && e["body"]["kind"] == "clear").cloned().collect()
}

#[tokio::test]
async fn uc_chat_clear_1_a_quiet_hour_clears_once_and_stops_the_worker() {
    let (env, thread) = quiet_chat().await;
    assert_eq!(env.state.workers.len(), 1);
    let now = nier::db::now_ms() + 2 * HOUR_MS;
    nier::services::workers::sweep_once(&env.state, now).await;
    let marks = clears(&env.events(thread).await);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0]["body"]["text"], "Context cleared after an hour of quiet");
    assert_eq!(env.state.workers.len(), 0);
    nier::services::workers::sweep_once(&env.state, now + HOUR_MS).await;
    assert_eq!(clears(&env.events(thread).await).len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_1b_a_new_message_after_the_clear_starts_a_new_quiet_period() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "back again"}))).await;
    env.settle(thread).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 10 * 60_000).await;
    assert_eq!(clears(&env.events(thread).await).len(), 1);
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert_eq!(clears(&env.events(thread).await).len(), 2);
}

#[tokio::test]
async fn uc_chat_clear_1c_zero_turns_it_off() {
    let env = common::env_with(|c| {
        c.idle_swap_secs = 1_000_000;
        c.chat_idle_clear_secs = 0;
    })
    .await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 100 * HOUR_MS).await;
    assert!(clears(&env.events(thread).await).is_empty());
}

#[tokio::test]
async fn uc_chat_clear_2_ten_quiet_minutes_clear_nothing() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 10 * 60_000).await;
    assert!(clears(&env.events(thread).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_3_a_normal_topic_is_never_cleared_by_quiet() {
    let env = common::env_with(|c| c.idle_swap_secs = 1_000_000).await;
    let t = env.new_thread("job").await;
    warm(&env, t).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert!(clears(&env.events(t).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_4_an_open_pending_item_blocks_the_clear() {
    let (env, thread) = quiet_chat().await;
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert!(clears(&env.events(thread).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_5_events_before_the_marker_stay_in_the_page_and_in_search() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    let events = env.events(thread).await;
    assert!(events.iter().any(|e| e["kind"] == "user_text" && e["body"]["text"] == "remember the zebrafish"), "{events:?}");
    assert_eq!(clears(&events).len(), 1);
    let (s, hits) = env.call("GET", "/api/search?q=zebrafish", None).await;
    assert_eq!(s, 200);
    assert!(!hits.as_array().unwrap().is_empty(), "{hits}");
}

#[tokio::test]
async fn uc_chat_12b_a_topic_worker_starts_with_the_command_and_settings_it_had_before() {
    let env = common::env_with(|c| (c.default_model, c.default_effort) = ("opus".into(), "medium".into())).await;
    let thread = env.new_thread("photos").await;
    warm(&env, thread).await;
    let spec = env.engine.spec(&env.engine.names()[0]).unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut config = AdapterConfig::new("claude".into(), env.dir.path().join("projects"), env.dir.path().join("workers"), "/opt/nier".into(), env.dir.path().join("sock"));
    config.ready_wait = Duration::from_millis(50);
    let _ = ClaudeCodeEngine::new(tmux.clone(), config).start(spec.clone()).await;
    let command = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap().args.pop().unwrap();
    let (command, session) = command.rsplit_once(" --session-id ").unwrap();
    let topic = env.topic_folder("photos").await;
    let id = topic.file_name().unwrap().to_string_lossy().into_owned();
    let path = |p: std::path::PathBuf| shell_quote(&p.to_string_lossy());
    let settings = spec.settings_dir.join("settings.json");
    let expected = format!(
        "claude --settings {} --mcp-config {} --model opus --permission-mode auto --effort medium --add-dir {} --add-dir {}",
        path(settings.clone()), path(spec.settings_dir.join("mcp.json")), path(env.state.config.scratch_dir.join(id)), path(env.state.config.repos_dir.clone())
    );
    assert_eq!((command, session.len()), (expected.as_str(), 36));
    let written: Value = serde_json::from_str(&std::fs::read_to_string(settings).unwrap()).unwrap();
    let handoffs = nier::platform::spellings(&topic).into_iter().map(|at| format!("{}/handoffs/**", rule_path(&at.to_string_lossy())));
    let allow: Vec<String> = handoffs.flat_map(|at| [format!("Write({at})"), format!("Edit({at})")]).chain(["mcp__nier__*".to_string()]).collect();
    assert_eq!(written["permissions"], json!({"allow": allow, "deny": []}));
    assert_eq!(written.as_object().unwrap().keys().collect::<Vec<_>>(), ["permissions", "hooks", "statusLine", "idleCompaction"]);
}

async fn sent(env: &common::Env) -> Vec<Value> {
    env.call("GET", "/api/chat/sent", None).await.1.as_array().unwrap().clone()
}

async fn stands(env: &common::Env, topic: &str) -> (String, Option<String>) {
    let list = sent(env).await;
    let d = list.iter().find(|d| d["topic"] == topic).unwrap_or_else(|| panic!("nothing sent to {topic}: {list:?}"));
    (d["state"].as_str().unwrap().into(), d["answer"].as_str().map(String::from))
}

async fn worker_in(env: &common::Env, topic: &str) -> String {
    let folder = env.topic_folder(topic).await;
    env.engine.names().into_iter().find(|n| env.engine.spec(n).unwrap().cwd == folder).unwrap()
}

/// Pushes one line of the agent and waits until the thread holds it.
async fn told(env: &common::Env, worker: &str, thread: i64, kind: EngineEventKind) {
    let before = env.events(thread).await.len();
    env.engine.push(worker, kind);
    common::wait_for("the pushed line", async || env.events(thread).await.len() > before).await;
}

fn answer(text: &str, stop: &str) -> EngineEventKind {
    EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: Some(stop.into()) }
}

async fn tool_done(env: &common::Env, worker: &str, thread: i64, id: &str) {
    told(env, worker, thread, EngineEventKind::ToolCall { id: id.into(), name: "Read".into(), input: json!({}) }).await;
    told(env, worker, thread, EngineEventKind::ToolResult { tool_use_id: id.into(), content: "ok".into(), is_error: false }).await;
}

#[tokio::test]
async fn uc_chat_13_what_chat_sent_says_where_each_message_stands() {
    let env = common::env().await;
    let mut topics = Vec::new();
    for name in ["photos", "garden", "diary"] {
        let thread = env.new_thread(name).await;
        warm(&env, thread).await;
        env.idle(thread).await;
        let id = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id;
        topics.push((id, thread));
    }
    let [(photos, photos_thread), (garden, garden_thread), (diary, diary_thread)] = topics[..] else { unreachable!() };
    sql(&env, "UPDATE topics SET private = 1 WHERE id = ?", diary).await;
    let (chat_id, thread) = chat(&env).await;
    warm(&env, thread).await;
    env.engine.set_silent(true);

    let never = press(&env, thread, json!({"topic_id": garden, "text": "never sent"})).await.unwrap()["item_id"].as_i64().unwrap();
    env.call("POST", &format!("/api/items/{never}/answer"), Some(json!({"choice": "dismiss"}))).await;
    assert!(sent(&env).await.is_empty());

    let card = route_to(&env, thread, photos, "import the new volumes\nall of them").await;
    env.settle(photos_thread).await;
    let list = sent(&env).await;
    assert_eq!((list.len(), list[0]["message"].as_str(), list[0]["event_id"] == card["result"]["event_id"]), (1, Some("import the new volumes"), true), "{list:?}");
    assert_eq!(stands(&env, "photos").await, ("working".into(), None));

    let worker = worker_in(&env, "photos").await;
    told(&env, &worker, photos_thread, answer("Reading the volumes.", "tool_use")).await;
    tool_done(&env, &worker, photos_thread, "t1").await;
    env.call("POST", &format!("/api/threads/{photos_thread}/messages"), Some(json!({"text": "and their covers"}))).await;
    env.settle(photos_thread).await;
    assert_eq!(stands(&env, "photos").await, ("working".into(), None), "a message inside the turn does not end it");
    told(&env, &worker, photos_thread, answer("Volumes imported.\nTwelve in all.", "end_turn")).await;
    env.engine.push(&worker, EngineEventKind::TurnEnd);
    env.idle(photos_thread).await;
    assert_eq!(stands(&env, "photos").await, ("finished".into(), Some("Volumes imported.".into())), "Nier saw the turn end");
    env.call("POST", &format!("/api/threads/{photos_thread}/messages"), Some(json!({"text": "now something else"}))).await;
    env.settle(photos_thread).await;
    common::wait_for("the topic working again", async || env.state.workers.get(photos_thread).unwrap().read(|s| s.working)).await;
    assert_eq!(stands(&env, "photos").await, ("answered".into(), Some("Volumes imported.".into())), "a later turn is not the answer to what was sent");

    route_to(&env, thread, garden, "plan the beds").await;
    env.settle(garden_thread).await;
    sql(&env, "INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)", garden_thread).await;
    assert_eq!(stands(&env, "garden").await, ("waiting".into(), None));
    sql(&env, "DELETE FROM pending WHERE thread_id = ?", garden_thread).await;
    env.engine.push(&worker_in(&env, "garden").await, EngineEventKind::TurnEnd);
    env.idle(garden_thread).await;
    assert_eq!(stands(&env, "garden").await, ("no_answer".into(), None));

    route_to(&env, thread, diary, "note the party").await;
    env.settle(diary_thread).await;
    let lines = nier::services::dispatches::lines(&env.state).await.unwrap();
    assert!(lines[0].starts_with(&format!("#{diary} diary: note the party (sent ")) && lines[0].ends_with(')'), "a private topic says nothing: {lines:?}");
    assert!(lines[1].starts_with(&format!("#{garden} garden: plan the beds (sent ")) && lines[1].ends_with(") - no answer yet"), "{lines:?}");
    assert!(lines[2].ends_with(") - answered: \"Volumes imported.\""), "{lines:?}");

    let row = nier::db::topics::get_topic(&env.state.pool, chat_id).await.unwrap().unwrap();
    let block = nier::services::topics::topic_block(&env.state, &row, thread, "claude-code").await.unwrap();
    assert_eq!(block.sent, lines[..2], "the answered one is not repeated at start");
}

#[tokio::test]
async fn uc_chat_16_an_unguarded_engine_is_named_and_its_topic_work_is_said() {
    let env = common::env().await;
    env.new_thread("photos").await;
    let album = env.topic_folder("photos").await.join("out/a.md");
    let (_, thread) = chat(&env).await;
    sql(&env, "UPDATE threads SET engine = 'codex' WHERE id = ?", thread).await;
    warm(&env, thread).await;
    env.idle(thread).await;
    let notices = async || -> Vec<String> { env.events(thread).await.iter().filter(|e| e["kind"] == "notice").map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect() };
    assert!(notices().await.iter().any(|n| n.starts_with("Chat is not guarded on Codex")), "{:?}", notices().await);
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "fix it"}))).await;
    env.settle(thread).await;
    let worker = env.engine.names().remove(0);
    let note = env.engine.spec(&worker).unwrap().cwd.join("out/note.md");
    let calls = [
        ("a", "Bash", json!({"command": "/bin/bash -lc 'cd /x && git commit -am x'"}), false),
        ("b", "Edit", json!({"file_path": album}), false),
        ("c", "Bash", json!({"command": "git push"}), true),
        ("d", "Write", json!({"file_path": note}), false),
    ];
    for (id, name, input, is_error) in calls {
        told(&env, &worker, thread, EngineEventKind::ToolCall { id: id.into(), name: name.into(), input }).await;
        told(&env, &worker, thread, EngineEventKind::ToolResult { tool_use_id: id.into(), content: String::new(), is_error }).await;
    }
    env.engine.push(&worker, EngineEventKind::TurnEnd);
    let wanted = format!("Chat did topic work here: git commit -am x; write {}. To move it to a topic of its own, choose \"Split from here...\" on your message.", album.display());
    common::wait_for("the notice", async || notices().await.contains(&wanted)).await;
}

async fn visit(env: &common::Env, thread: i64) {
    let (status, v) = env.call("POST", &format!("/api/threads/{thread}/read"), Some(json!({}))).await;
    assert_eq!(status, 200, "{v}");
    tokio::time::sleep(Duration::from_millis(5)).await;
}

async fn seen(env: &common::Env) -> bool {
    sent(env).await[0]["seen"].as_bool().unwrap()
}

#[tokio::test]
async fn uc_chat_18_a_visit_hides_what_was_sent_until_something_new_happens() {
    let env = common::env().await;
    let photos_thread = env.new_thread("photos").await;
    warm(&env, photos_thread).await;
    env.idle(photos_thread).await;
    let photos = nier::db::topics::get_thread(&env.state.pool, photos_thread).await.unwrap().unwrap().topic_id;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    env.engine.set_silent(true);
    let mut stream = env.state.bus.subscribe();
    route_to(&env, thread, photos, "import the new volumes").await;
    env.settle(photos_thread).await;
    assert!(!seen(&env).await);
    visit(&env, photos_thread).await;
    assert!(seen(&env).await, "a request still working stays away once its topic was visited");
    let said = std::iter::from_fn(|| stream.try_recv().ok()).any(|m| matches!(m, nier::services::stream::StreamMsg::Visit { thread_id, .. } if thread_id == photos_thread));
    assert!(said, "the other windows are told");

    sql(&env, "INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 9999999999999)", photos_thread).await;
    assert!(!seen(&env).await, "it now waits for the person");
    sql(&env, "DELETE FROM pending WHERE thread_id = ?", photos_thread).await;
    assert!(seen(&env).await);

    let worker = worker_in(&env, "photos").await;
    told(&env, &worker, photos_thread, answer("Volumes imported.", "end_turn")).await;
    env.engine.push(&worker, EngineEventKind::TurnEnd);
    env.idle(photos_thread).await;
    assert!(!seen(&env).await, "it finished after the visit");
    visit(&env, photos_thread).await;
    assert!(seen(&env).await);
    let after_restart = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    let list = nier::services::dispatches::list(&after_restart).await.unwrap();
    assert!(list[0].seen && list[0].state == nier::services::dispatches::DispatchState::Answered, "{list:?}");
    assert_eq!(nier::services::dispatches::lines(&after_restart).await.unwrap().len(), 1, "Chat still reads it");
}

#[tokio::test]
async fn uc_chat_19_a_note_waits_for_the_topics_next_message_and_wakes_nobody() {
    let env = common::env().await;
    let photos_thread = env.new_thread("photos").await;
    let photos = nier::db::topics::get_thread(&env.state.pool, photos_thread).await.unwrap().unwrap().topic_id;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    assert!(press(&env, thread, json!({"new_topic": "x", "text": "y", "note": true})).await.is_err());
    let out = press(&env, thread, json!({"topic_id": photos, "text": "Originals are never deleted.", "note": true})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!((card["what"].as_str(), card["name"].as_str(), card["choices"][0]["label"].as_str()), (Some("note"), Some("photos"), Some("Note it in photos")));
    let (status, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!((status.as_u16(), v["closed"]["line"].as_str()), (200, Some("noted for photos")), "{v}");
    assert!(env.events(photos_thread).await.is_empty() && env.engine.names().len() == 1, "the topic is not woken");
    assert!(env.events(thread).await.iter().any(|e| e["body"]["text"] == "Note kept for photos: it reads it with its next message."));
    assert!(sent(&env).await.is_empty(), "a note is not a request");

    env.call("POST", &format!("/api/threads/{photos_thread}/messages"), Some(json!({"text": "/compact"}))).await;
    env.call("POST", &format!("/api/threads/{photos_thread}/messages"), Some(json!({"text": "sort the albums"}))).await;
    env.settle(photos_thread).await;
    let events = env.events(photos_thread).await;
    let notes: Vec<usize> = events.iter().enumerate().filter(|(_, e)| e["kind"] == "note").map(|(at, _)| at).collect();
    let message = events.iter().position(|e| e["body"]["text"] == "sort the albums").unwrap();
    assert_eq!((notes.len(), notes[0] + 1, events[notes[0]]["body"]["text"].as_str()), (1, message, Some("Originals are never deleted.")), "{events:?}");
    let worker = worker_in(&env, "photos").await;
    let read = env.engine.sent(&worker).into_iter().find(|t| t.starts_with("sort the albums")).unwrap();
    assert!(read.contains("For your information, no work asked (noted in the user's Chat):\n- Originals are never deleted."), "{read}");

    env.idle(photos_thread).await;
    env.call("POST", &format!("/api/threads/{photos_thread}/messages"), Some(json!({"text": "and label them"}))).await;
    env.settle(photos_thread).await;
    assert_eq!(env.events(photos_thread).await.iter().filter(|e| e["kind"] == "note").count(), 1, "read once");
}
