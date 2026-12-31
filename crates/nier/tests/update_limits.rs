mod common;
use axum::body::Body;
use axum::http::Request;
use common::Env;
use common::scan::router_routes;
use common::updates::*;
use http_body_util::BodyExt;
use nier::db::update_runs;
use nier::services::agent_keys;
use nier::services::chat_guard;
use nier::services::model::verb::REGISTRY;
use nier::services::update_prompts::file::PromptFile;
use nier::services::update_prompts::limits::{self, RULES, Rule, VERBS};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use tower::ServiceExt;

const UNLIT: &str = "topics: {has_goal: false}";

struct Rig {
    env: Env,
    garden: i64,
    shed: i64,
    diary: i64,
    tasks: Vec<i64>,
    thread: i64,
    key: String,
}

fn files() -> Vec<PromptFile> {
    vec![prompt("tasks"), prompt_of("goals", "goals", "", UNLIT), prompt_of("topics", "topics", "", UNLIT), prompt_of("threads", "threads", "", UNLIT)]
}

async fn thread_of(env: &Env, topic: i64) -> i64 {
    sqlx::query_scalar("SELECT min(id) FROM threads WHERE topic_id = ?").bind(topic).fetch_one(&env.state.pool).await.unwrap()
}

async fn add_worker(env: &Env, thread: i64, id: i64) -> String {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, 'fake', ?, ?, 'warm', 1, 1)")
        .bind(id)
        .bind(thread)
        .bind(format!("nier-{id}"))
        .bind(token_hash(&format!("token-{id}")))
        .execute(&env.state.pool)
        .await
        .unwrap();
    agent_keys::create_for_worker(&env.state.pool, id).await.unwrap()
}

/// Two listed tasks in garden, shed without a goal, diary private; the agent of the update conversation, and no run yet.
async fn rig() -> Rig {
    let mut env = common::env().await;
    let (garden, shed, diary) = (topic(&env, "garden").await, topic(&env, "shed").await, topic(&env, "diary").await);
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(diary).execute(&env.state.pool).await.unwrap();
    let tasks = vec![later(&env, garden, "water").await, later(&env, garden, "prune").await];
    start(&mut env, files()).await;
    let thread = row(&env, "tasks").await.thread_id.unwrap();
    let key = add_worker(&env, thread, 41).await;
    Rig { env, garden, shed, diary, tasks, thread, key }
}

impl Rig {
    /// Ends any run and opens one of this prompt, listing the two tasks or the topics garden and shed.
    async fn run(&self, prompt: &str) -> i64 {
        sqlx::query("UPDATE update_runs SET ended = 2, result = 'done' WHERE ended IS NULL").execute(&self.env.state.pool).await.unwrap();
        set_state(&self.env, prompt, "accepted").await;
        let (subject, ids) = if prompt == "tasks" { ("item", self.tasks.clone()) } else { ("topic", vec![self.garden, self.shed]) };
        update_runs::start(&self.env.state.pool, prompt, self.thread, subject, &ids, 1).await.unwrap().unwrap()
    }

    async fn call_as(&self, key: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let body = (method != "GET").then_some(body);
        let (status, v) = self.env.call_with(method, path, body, &[("authorization", &format!("Bearer {key}"))]).await;
        (status.as_u16(), v)
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        self.call_as(&self.key, method, path, body).await
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.call("GET", path, Value::Null).await
    }

    async fn close(&self, item: i64) -> (u16, Value) {
        self.call("POST", &format!("/api/agent/items/{item}/close"), json!({})).await
    }

    async fn internal(&self, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let req = Request::builder().method(method).uri(path).header("x-nier-worker", token).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let res = nier::internal::router(self.env.state.clone()).oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

fn kind_of(prompt: &str) -> &'static str {
    match prompt {
        "tasks" => "Tasks",
        "goals" => "Goals",
        "topics" => "Topics",
        "threads" => "Threads",
        _ => "",
    }
}

#[test]
fn every_agent_route_has_a_rule() {
    let routes: Vec<(String, String)> = router_routes(include_str!("../src/http/agent/mod.rs")).into_iter().map(|(m, p)| (m.to_uppercase(), p)).collect();
    let missing: Vec<_> = routes.iter().filter(|(m, p)| !RULES.iter().any(|(rm, rp, _)| rm == m && rp == p)).collect();
    assert!(missing.is_empty(), "say what an update may do there, in limits::RULES: {missing:?}");
    assert_eq!(RULES.len(), routes.len(), "a rule without a route");
}

#[tokio::test]
async fn every_route_with_no_run_and_with_a_run_of_each_kind() {
    let r = rig().await;
    let other = thread_of(&r.env, r.shed).await;
    for prompt in ["", "tasks", "goals", "topics", "threads"] {
        if !prompt.is_empty() {
            r.run(prompt).await;
        }
        for (method, route, rule) in RULES {
            let id = match route {
                p if p.starts_with("/api/agent/items/") => r.tasks[0],
                p if p.starts_with("/api/agent/threads/") => thread_of(&r.env, r.garden).await,
                _ => 999_999,
            };
            let path = route.replace("{reference}", &r.garden.to_string()).replace("{id}", &id.to_string());
            let body = match *route {
                "/api/agent/items" => json!({"topic": r.garden.to_string(), "kind": "later", "text": "new", "owner": "agent", "dry_run": true}),
                "/api/agent/topics/{reference}/merge" => json!({"into": r.shed.to_string(), "dry_run": true}),
                "/api/agent/topics/{reference}/move" => json!({"area": r.shed.to_string(), "dry_run": true}),
                "/api/agent/topics/{reference}/rename" => json!({"name": "beds", "dry_run": true}),
                "/api/agent/topics/{reference}/info" => json!({"goal": "grow", "dry_run": true}),
                "/api/agent/threads/{id}/move" => json!({"to": r.shed.to_string(), "dry_run": true}),
                "/api/agent/threads/{id}/events/move" => json!({"from_event": 1, "to_thread": other, "dry_run": true}),
                "/api/agent/update/reviewed" if prompt == "tasks" => json!({"subject": "item", "id": r.tasks[1], "reason": "kept"}),
                "/api/agent/update/reviewed" => json!({"subject": "topic", "id": r.shed, "reason": "kept"}),
                _ => json!({"dry_run": true}),
            };
            let (status, v) = r.call(method, &path, body).await;
            let refused = match rule {
                Rule::Never => true,
                Rule::Change(kind, _) => format!("{kind:?}") != kind_of(prompt),
                Rule::OwnUndo | Rule::Run => prompt.is_empty(),
                Rule::Read(_) | Rule::List => false,
            };
            assert_eq!(status == 403, refused, "run {prompt:?}: {method} {path} answered {status} {v}");
        }
    }
}

#[tokio::test]
async fn only_the_listed_tasks_and_the_ones_the_run_added() {
    let r = rig().await;
    let newer = later(&r.env, r.garden, "newer").await;
    r.run("tasks").await;
    let (status, v) = r.close(newer).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(v["error"], "This update may change: tasks, and only the 2 it listed. That one is not among them. Do not look for another way: say it in one line to the user.");
    let logged: (i64, String) = sqlx::query_as("SELECT status, route FROM agent_writes ORDER BY id DESC LIMIT 1").fetch_one(&r.env.state.pool).await.unwrap();
    assert_eq!(logged, (403, "POST /api/agent/items/{id}/close".to_string()));
    let (status, v) = r.call("POST", &format!("/api/agent/topics/{}/rename", r.garden), json!({"name": "beds"})).await;
    assert!(status == 403 && v["error"].as_str().unwrap().contains("Topics are not among them."), "{v}");

    let (status, added) = r.call("POST", "/api/agent/items", json!({"topic": r.garden.to_string(), "kind": "later", "text": "added", "owner": "agent"})).await;
    assert_eq!(status, 200, "{added}");
    let added = added["item"]["id"].as_i64().unwrap();
    assert_eq!(r.close(added).await.0, 200);
    let (status, closed) = r.close(r.tasks[0]).await;
    assert_eq!(status, 200, "{closed}");
    let actor: String = sqlx::query_scalar("SELECT actor FROM sort_applied ORDER BY id DESC LIMIT 1").fetch_one(&r.env.state.pool).await.unwrap();
    assert_eq!(actor, "agent:update:1");

    sqlx::query("UPDATE items SET source_file = 'todo.md', source_line = 1 WHERE id = ?").bind(r.tasks[1]).execute(&r.env.state.pool).await.unwrap();
    let (status, v) = r.close(r.tasks[1]).await;
    assert!(status == 200 || status == 403, "{v}");
}

#[tokio::test]
async fn a_private_topic_does_not_exist_for_the_run_even_made_private_during_it() {
    let r = rig().await;
    let secret = later(&r.env, r.diary, "secret").await;
    let hidden = thread_of(&r.env, r.diary).await;
    r.run("tasks").await;
    assert_eq!(r.close(secret).await.0, 404);
    assert_eq!(r.get(&format!("/api/agent/topics/{}", r.diary)).await.0, 404);
    assert_eq!(r.get(&format!("/api/agent/threads/{hidden}/events")).await.0, 404);
    let (status, items) = r.get("/api/agent/items?private=true").await;
    assert!(status == 200 && !items.to_string().contains("secret"), "{items}");
    let (_, topics) = r.get("/api/agent/topics").await;
    assert!(!topics.to_string().contains("diary"), "{topics}");
    r.run("topics").await;
    for (verb, field) in [("merge", "into"), ("move", "area")] {
        let (status, v) = r.call("POST", &format!("/api/agent/topics/{}/{verb}", r.garden), json!({field: r.diary.to_string()})).await;
        assert_eq!(status, 404, "{verb} {v}");
    }
    r.run("tasks").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(r.garden).execute(&r.env.state.pool).await.unwrap();
    assert_eq!(r.close(r.tasks[0]).await.0, 404);
    assert_eq!(r.get("/api/agent/update/left").await.1["left"], json!([]));
}

#[tokio::test]
async fn a_topic_is_named_by_its_id() {
    let r = rig().await;
    for path in ["/api/agent/topics/garden", "/api/agent/items?topic=garden", "/api/agent/topics/dia"] {
        let (status, v) = r.get(path).await;
        assert_eq!((status, v["error"].as_str()), (400, Some("give the topic's id")), "{path}");
    }
    r.run("tasks").await;
    let (status, v) = r.call("POST", &format!("/api/agent/items/{}/update", r.tasks[0]), json!({"topic": "shed"})).await;
    assert_eq!(status, 400, "{v}");
}

#[tokio::test]
async fn a_goals_run_writes_the_goal_of_a_topic_without_one() {
    let r = rig().await;
    r.run("goals").await;
    let path = format!("/api/agent/topics/{}/info", r.garden);
    let (status, v) = r.call("POST", &path, json!({"goal": "grow", "notes": "n"})).await;
    assert!(status == 403 && v["error"].as_str().unwrap().contains("Only the goal"), "{v}");
    let (status, first) = r.call("POST", &path, json!({"goal": "grow"})).await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(r.call("POST", &path, json!({"goal": "grow food"})).await.0, 200, "its own goal");
    sqlx::query("UPDATE topics SET goal = 'mine' WHERE id = ?").bind(r.shed).execute(&r.env.state.pool).await.unwrap();
    let (status, v) = r.call("POST", &format!("/api/agent/topics/{}/info", r.shed), json!({"goal": "theirs"})).await;
    assert!(status == 403 && v["error"].as_str().unwrap().contains("already has a goal"), "{v}");
}

#[tokio::test]
async fn a_run_undoes_its_own_changes_only() {
    let r = rig().await;
    let token = agent_keys::create(&r.env.state.pool, "writer", "write").await.unwrap();
    let foreign = r.call_as(&token, "POST", &format!("/api/agent/items/{}/close", r.tasks[1]), json!({})).await.1["id"].as_i64().unwrap();
    r.run("tasks").await;
    let (status, v) = r.call("POST", &format!("/api/agent/undo/{foreign}"), json!({"dry_run": false})).await;
    assert_eq!(status, 403, "{v}");
    let mine = r.close(r.tasks[0]).await.1["id"].as_i64().unwrap();
    let (status, v) = r.call("POST", &format!("/api/agent/undo/{mine}"), json!({"dry_run": false})).await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn the_limit_ends_with_the_run_and_other_agents_keep_todays_rights() {
    let r = rig().await;
    let elsewhere = later(&r.env, r.shed, "rake").await;
    let ordinary = add_worker(&r.env, thread_of(&r.env, r.garden).await, 42).await;
    let person = agent_keys::create(&r.env.state.pool, "writer", "write").await.unwrap();
    r.run("tasks").await;
    for key in [&ordinary, &person] {
        let (status, v) = r.call_as(key, "POST", &format!("/api/agent/topics/{}/info", r.shed), json!({"notes": "n", "dry_run": true})).await;
        assert_eq!(status, 200, "{v}");
        assert_eq!(r.call_as(key, "GET", "/api/agent/topics/shed", Value::Null).await.0, 200);
    }
    assert_eq!(r.call_as(&person, "POST", &format!("/api/agent/items/{elsewhere}/close"), json!({})).await.0, 200);
    sqlx::query("UPDATE update_runs SET ended = 2, result = 'done'").execute(&r.env.state.pool).await.unwrap();
    let (status, v) = r.close(r.tasks[0]).await;
    assert_eq!((status, v["error"].as_str()), (403, Some("No update is running: this conversation changes nothing. Do not look for another way: say it in one line to the user.")));
}

#[tokio::test]
async fn the_tools_of_an_update_conversation() {
    let r = rig().await;
    let ordinary = thread_of(&r.env, r.garden).await;
    for verb in REGISTRY.iter().map(|v| v.name) {
        assert_eq!(limits::tool(&r.env.state, r.thread, Some(verb)).await.is_ok(), VERBS.contains(&verb), "{verb}");
        assert!(limits::tool(&r.env.state, ordinary, Some(verb)).await.is_ok(), "{verb}");
    }
    assert!(VERBS.iter().all(|v| REGISTRY.iter().any(|k| k.name == *v)), "a tool that does not exist");
    r.run("tasks").await;
    let (status, v) = r.internal("token-41", "POST", "/internal/button", json!({"verb": "item-done", "text": "x", "data": {"id": r.tasks[0]}})).await;
    assert_eq!(status, 403, "{v}");
    let (status, v) = r.internal("token-41", "POST", "/internal/message", json!({"topic": "garden", "text": "do it"})).await;
    assert_eq!(status, 403, "{v}");
    let (status, v) = r.internal("token-41", "GET", "/internal/topics", Value::Null).await;
    assert!(status == 200 && !v.to_string().contains("diary") && v.to_string().contains("garden"), "{v}");
}

#[tokio::test]
async fn the_rows_left_and_the_ones_left_on_purpose() {
    let r = rig().await;
    let person = agent_keys::create(&r.env.state.pool, "writer", "write").await.unwrap();
    assert_eq!(r.get("/api/agent/update/left").await.0, 403);
    r.run("tasks").await;
    assert_eq!(r.call_as(&person, "GET", "/api/agent/update/left", Value::Null).await.0, 403);
    let (status, v) = r.get("/api/agent/update/left").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!((&v["prompt"], &v["may_change"], &v["total"], &v["reviewed"], v["left"].as_array().unwrap().len()), (&json!("tasks"), &json!(["tasks"]), &json!(2), &json!(0), 2));
    let mark = async |id: i64, reason: String| r.call("POST", "/api/agent/update/reviewed", json!({"subject": "item", "id": id, "reason": reason})).await;
    assert_eq!(mark(r.tasks[0], " ".into()).await.0, 400);
    assert_eq!(mark(r.tasks[0], "x".repeat(301)).await.0, 400);
    assert_eq!(mark(999, "no".into()).await.0, 403);
    assert_eq!(mark(r.tasks[0], "yours".into()).await, (200, json!({"left": 1})));
    assert_eq!(mark(r.tasks[0], "only you can".into()).await, (200, json!({"left": 1})));
    let reasons: Vec<String> = sqlx::query_scalar("SELECT reason FROM update_reviewed").fetch_all(&r.env.state.pool).await.unwrap();
    assert_eq!(reasons, ["only you can"]);
    let card = view(&r.env, "tasks").await;
    assert_eq!((&card["run"]["total"], card["run"]["left"].as_array().unwrap().len(), &card["run"]["kept"][0]["label"], &card["run"]["kept"][0]["reason"]), (&json!(2), 1, &json!("water"), &json!("only you can")));
}

#[tokio::test]
async fn the_shell_rules_of_the_update_conversation() {
    let r = rig().await;
    let topic = async |id: i64| nier::db::topics::get_topic(&r.env.state.pool, id).await.unwrap().unwrap();
    let update = nier::db::topics::get_thread(&r.env.state.pool, r.thread).await.unwrap().unwrap().topic_id;
    let rules = chat_guard::confine(&r.env.state, &topic(update).await).await.unwrap().unwrap().join("\n");
    let diary = topic(r.diary).await.folder;
    for wanted in ["Bash(*agent-key*)", "PowerShell(*agent-key*)", &r.env.state.config.db_path.to_string_lossy(), &diary] {
        assert!(rules.contains(wanted.trim_start_matches('/')), "{wanted} in {rules}");
    }
    assert!(!rules.contains(&topic(r.garden).await.folder), "{rules}");
    assert!(chat_guard::confine(&r.env.state, &topic(r.garden).await).await.unwrap().is_none());
}
