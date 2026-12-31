mod common;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::phone::{HOST, URL, phone, phone_env, send};
use common::scan::router_routes;
use common::Env;
use http_body_util::BodyExt;
use nier::db::items::NewItem;
use nier::services::pending::{Decision, hold_permission};
use nier::services::phone_rights::ALLOWED;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::task::JoinHandle;
use tower::ServiceExt;

const OPEN_TO_ANYONE: &[(&str, &str)] = &[("GET", "/api/health"), ("GET", "/auth/sso"), ("POST", "/auth/phone"), ("GET", "/preview/{token}")];

const COMPUTER: &[(&str, &str)] = &[
    ("GET", "/api/phones"),
    ("POST", "/api/phones/pair"),
    ("DELETE", "/api/phones/{id}"),
    ("POST", "/api/update"),
    ("GET", "/api/options"),
    ("PUT", "/api/options/{id}"),
    ("GET", "/api/plan-prices"),
    ("PUT", "/api/plan-prices/{engine}"),
    ("PUT", "/api/rules/{id}"),
    ("POST", "/api/rules/repo"),
    ("DELETE", "/api/rules/repo"),
    ("POST", "/api/reader/{repo}/refresh"),
    ("POST", "/api/threads/{id}/background"),
    ("POST", "/api/subagents/{id}/stop"),
    ("POST", "/api/threads/{id}/rewind"),
    ("POST", "/api/threads/{id}/resume-full"),
    ("POST", "/api/threads/{id}/command"),
    ("POST", "/api/threads/{id}/mode"),
    ("POST", "/api/threads/{id}/engine"),
    ("POST", "/api/threads/{id}/model"),
    ("POST", "/api/threads/{id}/move"),
    ("POST", "/api/threads/{id}/rename"),
    ("POST", "/api/threads/{id}/archive"),
    ("POST", "/api/threads/{id}/unarchive"),
    ("POST", "/api/topics/{id}/archive"),
    ("POST", "/api/topics/{id}/unarchive"),
    ("POST", "/api/topics/{id}/kind"),
    ("POST", "/api/topics/{id}/engine"),
    ("POST", "/api/topics/{id}/split"),
    ("PATCH", "/api/topics/{id}"),
    ("POST", "/api/topics/{id}/folder/open"),
    ("DELETE", "/api/topics/{id}/permissions/{rule_id}"),
    ("POST", "/api/items/{id}/run"),
    ("POST", "/api/todo/import"),
    ("POST", "/api/transcripts/scan"),
    ("POST", "/api/upkeep/retention"),
    ("POST", "/api/upkeep/large"),
    ("POST", "/api/upkeep/culled"),
    ("POST", "/api/sort/propose"),
    ("POST", "/api/sort/sessions/propose"),
    ("POST", "/api/sort/weekly"),
    ("POST", "/api/dev/root-test"),
    ("POST", "/api/slots/{n}/pin"),
    ("POST", "/api/threads/{id}/listeners"),
    ("PUT", "/api/listeners/{id}"),
    ("DELETE", "/api/listeners/{id}"),
    ("POST", "/api/listeners/{id}/state"),
    ("POST", "/api/listeners/{id}/check"),
    ("GET", "/api/listeners/{id}/secret"),
    ("POST", "/api/listeners/{id}/secret"),
    ("PUT", "/api/listeners/{id}/secret"),
    ("GET", "/api/hook-address"),
    ("PUT", "/api/hook-address"),
    ("DELETE", "/api/hook-address"),
];

const PHONE_WRITES: &[(&str, &str)] = &[
    ("POST", "/api/topics"),
    ("POST", "/api/topics/open"),
    ("POST", "/api/topics/{id}/items/send"),
    ("POST", "/api/topics/{id}/folder/preview"),
    ("PUT", "/api/topics/{id}/folder/in/{name}"),
    ("PUT", "/api/slots"),
    ("POST", "/api/update-prompts/{id}/answer"),
    ("POST", "/api/update-prompts/{id}/undo"),
    ("POST", "/api/items/{id}/answer"),
    ("POST", "/api/items/{id}/undo"),
    ("POST", "/api/items/{id}/dismiss"),
    ("POST", "/api/sort/proposals/{id}/accept"),
    ("POST", "/api/sort/proposals/{id}/refuse"),
    ("POST", "/api/sort/accept-all"),
    ("POST", "/api/sort/applied/{id}/undo"),
    ("POST", "/api/pending/{id}/answer"),
    ("POST", "/api/threads/{id}/messages"),
    ("POST", "/api/threads/{id}/messages/{event_id}/retry"),
    ("DELETE", "/api/threads/{id}/messages/{event_id}"),
    ("POST", "/api/threads/{id}/held/send"),
    ("DELETE", "/api/threads/{id}/held/{held_id}"),
    ("POST", "/api/threads/{id}/btw"),
    ("POST", "/api/threads/{id}/read"),
    ("POST", "/api/threads/{id}/interrupt"),
    ("POST", "/api/threads/{id}/pause"),
    ("POST", "/api/threads/{id}/done"),
    ("POST", "/api/threads/{id}/resume"),
];

fn owned(routes: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    routes.iter().map(|(m, p)| (m.to_string(), p.to_string())).collect()
}

fn source(file: &str) -> BTreeSet<(String, String)> {
    let text = std::fs::read_to_string(format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    router_routes(&text).into_iter().map(|(m, p)| (m.to_uppercase(), p)).collect()
}

fn filled(path: &str) -> String {
    path.split('/').map(|part| if part.starts_with('{') { "1" } else { part }).collect::<Vec<_>>().join("/")
}

/// The status, and the error only of a refusal: the live stream never ends.
async fn reach(env: &Env, method: &str, path: &str, cookie: &str) -> (StatusCode, String) {
    let req = Request::builder().method(method).uri(filled(path)).header("cookie", cookie).header("host", HOST).header("origin", URL);
    let res = env.app().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let status = res.status();
    if status != StatusCode::FORBIDDEN {
        return (status, String::new());
    }
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body["error"].as_str().unwrap_or_default().to_string())
}

#[tokio::test]
async fn every_route_is_listed_for_phones_or_refused_to_them() {
    let (allowed, computer, open) = (owned(ALLOWED), owned(COMPUTER), owned(OPEN_TO_ANYONE));
    let both: Vec<_> = allowed.intersection(&computer).collect();
    assert!(both.is_empty(), "in both lists: {both:?}");
    let listed: BTreeSet<_> = allowed.iter().chain(&computer).chain(&open).cloned().collect();
    let routes = source("lib.rs");
    let new: Vec<_> = routes.difference(&listed).collect();
    let gone: Vec<_> = listed.difference(&routes).collect();
    assert!(new.is_empty(), "say whether a phone may call: {new:?}");
    assert!(gone.is_empty(), "no such route: {gone:?}");
    let writes: BTreeSet<_> = allowed.iter().filter(|(m, _)| m != "GET").cloned().collect();
    assert_eq!(writes, owned(PHONE_WRITES));

    let env = phone_env().await;
    let cookie = phone(&env).await;
    for (method, path) in &computer {
        assert_eq!(reach(&env, method, path, &cookie).await, (StatusCode::FORBIDDEN, "computer-only".into()), "{method} {path}");
    }
    for (method, path) in &allowed {
        assert_ne!(reach(&env, method, path, &cookie).await.1, "computer-only", "{method} {path}");
    }
    for (method, path) in source("http/agent/mod.rs") {
        assert_eq!(reach(&env, &method, &path, &cookie).await.0, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    let (s, _, v) = send(&env, "POST", "/api/update", None, &[("cookie", &cookie), ("host", HOST), ("origin", URL)]).await;
    assert_eq!((s.as_u16(), v), (403, json!({"error": "computer-only", "hint": "Do this at the computer"})));
}

async fn full_phone(env: &Env) -> String {
    let cookie = phone(env).await;
    sqlx::query("UPDATE phones SET rights = 'full'").execute(&env.state.pool).await.unwrap();
    cookie
}

#[tokio::test]
async fn full_rights_skip_the_limits() {
    let env = phone_env().await;
    let cookie = full_phone(&env).await;
    for (method, path) in COMPUTER.iter().chain(ALLOWED) {
        assert_ne!(reach(&env, method, path, &cookie).await.1, "computer-only", "{method} {path}");
    }
}

async fn as_phone(env: &Env, cookie: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let (s, _, v) = send(env, method, path, Some(body), &[("cookie", cookie), ("host", HOST), ("origin", URL)]).await;
    (s.as_u16(), v)
}

async fn refused(env: &Env, cookie: &str, method: &str, path: &str, body: Value) {
    let (s, v) = as_phone(env, cookie, method, path, body.clone()).await;
    assert_eq!((s, v["error"].as_str()), (403, Some("computer-only")), "{method} {path} {body}");
}

#[tokio::test]
async fn me_says_when_the_caller_is_a_limited_phone() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    assert_eq!(as_phone(&env, &cookie, "GET", "/api/me", json!({})).await.1["phone"], true);
    assert_eq!(env.call("GET", "/api/me", None).await.1["phone"], false);
    let full = full_phone(&env).await;
    assert_eq!(as_phone(&env, &full, "GET", "/api/me", json!({})).await.1["phone"], false);
}

/// A permission a worker waits for: the answer it will get, the item and the pending ids.
async fn held(env: &Env, thread: i64, payload: Value) -> (JoinHandle<Decision>, i64, i64) {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 1).await;
    let mut worker = None;
    for _ in 0..200 {
        worker = sqlx::query_scalar::<_, i64>("SELECT id FROM workers WHERE thread_id = ?").bind(thread).fetch_optional(&env.state.pool).await.unwrap();
        if worker.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (state, worker) = (env.state.clone(), worker.expect("no worker"));
    let answer = tokio::spawn(async move { hold_permission(&state, thread, worker, payload).await.unwrap() });
    for _ in 0..200 {
        let row: Option<(i64, i64)> = sqlx::query_as("SELECT items.id, pending.id FROM items JOIN pending ON pending.id = items.pending_id WHERE pending.answered IS NULL").fetch_optional(&env.state.pool).await.unwrap();
        if let Some((item, pending)) = row {
            return (answer, item, pending);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no permission item");
}

fn bash() -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": "make test"}})
}

#[tokio::test]
async fn a_phone_allows_once_and_denies_but_never_always() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;

    let (answer, item, pending) = held(&env, thread, bash()).await;
    let (by_item, by_pending) = (format!("/api/items/{item}/answer"), format!("/api/pending/{pending}/answer"));
    refused(&env, &cookie, "POST", &by_item, json!({"choice": "allow_always"})).await;
    refused(&env, &cookie, "POST", &by_item, json!(["allow_always", null])).await;
    refused(&env, &cookie, "POST", &by_pending, json!({"choice": "allow_always"})).await;
    refused(&env, &cookie, "POST", &by_pending, json!({"allow": true, "choice": "allow_always"})).await;
    assert!(!answer.is_finished());
    assert_eq!(as_phone(&env, &cookie, "POST", &by_pending, json!({"choice": "allow"})).await.0, 200);
    let decision = answer.await.unwrap();
    assert!(decision.allow && decision.updated_permissions.is_empty());

    let (answer, item, _) = held(&env, thread, bash()).await;
    assert_eq!(as_phone(&env, &cookie, "POST", &format!("/api/items/{item}/answer"), json!({"choice": "deny"})).await.0, 200);
    assert!(!answer.await.unwrap().allow);
    let rules: i64 = sqlx::query_scalar("SELECT count(*) FROM perm_rules").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rules, 0);
}

#[tokio::test]
async fn a_phone_approves_a_plan_without_changing_the_mode() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;
    let (answer, item, pending) = held(&env, thread, json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "Do it"}})).await;
    let (by_item, by_pending) = (format!("/api/items/{item}/answer"), format!("/api/pending/{pending}/answer"));
    for choice in ["accept_edits", "allow", "allow_always"] {
        refused(&env, &cookie, "POST", &by_item, json!({"choice": choice})).await;
        refused(&env, &cookie, "POST", &by_pending, json!({"choice": choice})).await;
    }
    refused(&env, &cookie, "POST", &by_pending, json!({"allow": true})).await;
    assert!(!answer.is_finished());
    assert_eq!(as_phone(&env, &cookie, "POST", &by_item, json!({"choice": "manual"})).await.0, 200);
    assert!(answer.await.unwrap().allow);
}

#[tokio::test]
async fn a_phone_types_no_shell_line_slash_command_or_control_key() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;
    let messages = format!("/api/threads/{thread}/messages");
    for text in ["!rm -r work", "  !ls", "\n!ls", "/allowed-tools", "/review", "one\ntwo\u{1b}[Z", "x\u{7f}!ls", "a\u{3}"] {
        refused(&env, &cookie, "POST", &messages, json!({"text": text})).await;
        refused(&env, &cookie, "POST", &format!("/api/threads/{thread}/btw"), json!({"question": text})).await;
        refused(&env, &cookie, "POST", "/api/items/999/answer", json!({"choice": "x", "note": text})).await;
        refused(&env, &cookie, "POST", "/api/items/999/answer", json!({"choice": "send", "text": text})).await;
        refused(&env, &cookie, "POST", "/api/items/999/answer", json!({"choice": "y", "also": text})).await;
        refused(&env, &cookie, "POST", "/api/items/999/answer", json!({"choice": "y", "answers": {text: "y"}})).await;
        refused(&env, &cookie, "POST", "/api/pending/999/answer", json!({"answers": {text: "y"}})).await;
        refused(&env, &cookie, "POST", "/api/pending/999/answer", json!({"text": text})).await;
        refused(&env, &cookie, "POST", "/api/pending/999/answer", json!({"answers": {"Which?": text}})).await;
    }
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'user_text'").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(stored, 0);
    let (s, v) = as_phone(&env, &cookie, "POST", &messages, json!({"text": "Why! Look at /usr/bin\n\tagain"})).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn a_phone_types_no_slash_command_in_any_spelling() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let messages = format!("/api/threads/{}/messages", env.new_thread("job").await);
    for text in ["/Deploy now", "/foo.bar", "/d\u{e9}ploie", "/", "\u{feff}/permissions", "\u{feff}!id", "\u{200b}\u{2060} /deploy", "\u{ad}\u{3164}!id"] {
        refused(&env, &cookie, "POST", &messages, json!({"text": text})).await;
    }
    for text in ["/usr/bin is not found", "see /etc and !this"] {
        let (s, v) = as_phone(&env, &cookie, "POST", &messages, json!({"text": text})).await;
        assert_eq!(s, 200, "{text} {v}");
    }
}

#[tokio::test]
async fn a_phone_does_not_send_again_a_shell_line_typed_at_the_computer() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "!ls"}))).await;
    assert_eq!(s, 200, "{v}");
    let event = v["event_id"].as_i64().unwrap();
    refused(&env, &cookie, "POST", &format!("/api/threads/{thread}/messages/{event}/retry"), json!({})).await;
    nier::db::held::insert(&env.state.pool, thread, "!ls", 1, None).await.unwrap();
    refused(&env, &cookie, "POST", &format!("/api/threads/{thread}/held/send"), json!({})).await;
}

async fn item(env: &Env, new: NewItem) -> i64 {
    nier::db::items::insert(&env.state.pool, &new, nier::db::now_ms()).await.unwrap().id
}

fn card(kind: &str) -> NewItem {
    NewItem { kind: kind.into(), text: "Card".into(), short: "Card".into(), allow_other: true, ..Default::default() }
}

#[tokio::test]
async fn a_phone_changes_nothing_that_stays() {
    let env = phone_env().await;
    let cookie = phone(&env).await;

    refused(&env, &cookie, "POST", "/api/topics", json!({"name": "job", "kind": "task", "engine": "pi"})).await;
    let (s, topic) = as_phone(&env, &cookie, "POST", "/api/topics", json!({"name": "job", "kind": "task"})).await;
    assert_eq!(s, 200, "{topic}");
    let file = format!("/api/topics/{}/folder/in/photo.png", topic["id"].as_i64().unwrap());
    assert_eq!(as_phone(&env, &cookie, "PUT", &file, json!("one")).await.0, 201);
    refused(&env, &cookie, "PUT", &format!("{file}?replace=true"), json!("two")).await;

    let proposal = item(&env, NewItem { body: Some(json!({"verb": "rename", "data": {}}).to_string()), ..card("proposal") }).await;
    let question = json!({"verb": "scratch-worktree", "path": "/nowhere", "head": "a", "branch": "b", "fingerprint": "c"});
    let worktree = item(&env, NewItem { body: Some(question.to_string()), ..card("decision") }).await;
    refused(&env, &cookie, "POST", &format!("/api/items/{worktree}/answer"), json!({"choice": "remove"})).await;
    let listener = item(&env, NewItem { body: Some(json!({"verb": "propose-listener", "data": {}}).to_string()), ..card("proposal") }).await;
    refused(&env, &cookie, "POST", &format!("/api/items/{listener}/answer"), json!({"choice": "accept"})).await;
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM items WHERE state = 'open'").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(open, 3);

    assert_eq!(as_phone(&env, &cookie, "POST", &format!("/api/items/{worktree}/answer"), json!({"choice": "keep"})).await.0, 200);
    assert_eq!(as_phone(&env, &cookie, "POST", &format!("/api/items/{proposal}/dismiss"), json!({})).await.0, 200);
}

#[tokio::test]
async fn a_phone_accepts_refuses_and_undoes_proposals_as_the_computer_does() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    env.new_thread("job").await;
    let job = topic_id(&env, "job").await;

    let body = json!({"verb": "propose-topic", "data": {"name": "garden", "kind": "task"}});
    let asked = item(&env, NewItem { topic_id: Some(job), body: Some(body.to_string()), ..card("proposal") }).await;
    let (s, v) = as_phone(&env, &cookie, "POST", &format!("/api/items/{asked}/answer"), json!({"choice": "accept"})).await;
    assert_eq!(s, 200, "{v}");
    topic_id(&env, "garden").await;

    let pool = &env.state.pool;
    let run = nier::db::sort::insert_run(pool, None, 1, "full", nier::db::now_ms()).await.unwrap();
    let one = nier::db::sort::upsert_proposal(pool, run, job, "area", None, "why", nier::db::now_ms()).await.unwrap();
    let kind = || sqlx::query_scalar::<_, String>("SELECT kind FROM topics WHERE id = ?").bind(job).fetch_one(pool);
    let (s, v) = as_phone(&env, &cookie, "POST", &format!("/api/sort/proposals/{one}/accept"), json!({})).await;
    assert_eq!((s, v["state"].as_str()), (200, Some("accepted")), "{v}");
    assert_eq!(kind().await.unwrap(), "area");
    let applied = as_phone(&env, &cookie, "GET", "/api/sort/applied", json!(null)).await.1;
    let (s, v) = as_phone(&env, &cookie, "POST", &format!("/api/sort/applied/{}/undo", applied[0]["id"]), json!({"dry_run": false})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(kind().await.unwrap(), "task");

    let run = nier::db::sort::insert_run(pool, None, 1, "full", nier::db::now_ms()).await.unwrap();
    nier::db::sort::upsert_proposal(pool, run, job, "area", None, "why", nier::db::now_ms()).await.unwrap();
    let (s, v) = as_phone(&env, &cookie, "POST", "/api/sort/accept-all", json!({"run_id": run, "dry_run": false})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(kind().await.unwrap(), "area");

    let run = nier::db::sort::insert_run(pool, None, 1, "full", nier::db::now_ms()).await.unwrap();
    let last = nier::db::sort::upsert_proposal(pool, run, job, "task", None, "why", nier::db::now_ms()).await.unwrap();
    let (s, v) = as_phone(&env, &cookie, "POST", &format!("/api/sort/proposals/{last}/refuse"), json!({})).await;
    assert_eq!((s, v["state"].as_str()), (200, Some("refused")), "{v}");
    assert_eq!(kind().await.unwrap(), "area");
}

const KEYS: &str = "x\u{1b}[201~\u{1b}[Z";

const NO_TEXT: &[(&str, &str)] = &[
    ("POST", "/api/update-prompts/{id}/undo"),
    ("POST", "/api/topics/{id}/items/send"),
    ("PUT", "/api/slots"),
    ("POST", "/api/items/{id}/undo"),
    ("POST", "/api/items/{id}/dismiss"),
    ("POST", "/api/sort/proposals/{id}/refuse"),
    ("POST", "/api/sort/accept-all"),
    ("POST", "/api/sort/applied/{id}/undo"),
    ("POST", "/api/threads/{id}/messages/{event_id}/retry"),
    ("DELETE", "/api/threads/{id}/messages/{event_id}"),
    ("POST", "/api/threads/{id}/held/send"),
    ("DELETE", "/api/threads/{id}/held/{held_id}"),
    ("POST", "/api/threads/{id}/read"),
    ("POST", "/api/threads/{id}/interrupt"),
    ("POST", "/api/threads/{id}/pause"),
    ("POST", "/api/threads/{id}/done"),
    ("POST", "/api/threads/{id}/resume"),
];

async fn topic_id(env: &Env, name: &str) -> i64 {
    nier::db::topics::get_topic_by_name(&env.state.pool, name).await.unwrap().unwrap().id
}

#[tokio::test]
async fn no_text_field_of_a_route_a_phone_writes_takes_a_control_key() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;
    let (s, v) = as_phone(&env, &cookie, "POST", "/api/topics", json!({"name": "home", "kind": "area"})).await;
    assert_eq!(s, 200, "{v}");
    let (job, home) = (topic_id(&env, "job").await, topic_id(&env, "home").await);
    let answer = ("POST", "/api/items/{id}/answer");
    let pending = ("POST", "/api/pending/{id}/answer");
    let topics = ("POST", "/api/topics");
    let mut fields = vec![
        (topics, "/api/topics".to_string(), json!({"name": KEYS, "kind": "task"}), 400),
        (topics, "/api/topics".to_string(), json!({"name": KEYS, "kind": "task", "parent_topic": home}), 400),
        (("POST", "/api/topics/open"), "/api/topics/open".to_string(), json!({"name": KEYS, "create": true}), 400),
        (("POST", "/api/topics/{id}/folder/preview"), format!("/api/topics/{job}/folder/preview"), json!({"path": format!("out/{KEYS}")}), if cfg!(windows) { 400 } else { 404 }),
        (("PUT", "/api/topics/{id}/folder/in/{name}"), format!("/api/topics/{job}/folder/in/x%1B%5BZ.txt"), json!("x"), 403),
        (("POST", "/api/threads/{id}/messages"), format!("/api/threads/{thread}/messages"), json!({"text": KEYS}), 403),
        (("POST", "/api/threads/{id}/btw"), format!("/api/threads/{thread}/btw"), json!({"question": KEYS}), 403),
        (("POST", "/api/update-prompts/{id}/answer"), "/api/update-prompts/none/answer".to_string(), json!({"choice": "accept", "words": KEYS}), 403),
    ];
    for body in [json!({"action": KEYS}), json!({"action": "rename", "target": KEYS})] {
        fields.push((("POST", "/api/sort/proposals/{id}/accept"), "/api/sort/proposals/999/accept".to_string(), body, 403));
    }
    for body in [json!({"choice": KEYS}), json!({"note": KEYS}), json!({"choice": "y", "also": KEYS}), json!({"text": KEYS}), json!({"answers": {"Which?": KEYS}}), json!({"answers": {KEYS: "y"}})] {
        fields.push((answer, "/api/items/999/answer".to_string(), body, 403));
    }
    for body in [json!({"choice": KEYS}), json!({"text": KEYS}), json!({"answers": {"Which?": KEYS}}), json!({"answers": {KEYS: "y"}})] {
        fields.push((pending, "/api/pending/999/answer".to_string(), body, 403));
    }
    for (route, path, body, status) in &fields {
        let (s, v) = as_phone(&env, &cookie, route.0, path, body.clone()).await;
        assert_eq!(s, *status, "{path} {body} {v}");
    }
    let covered: BTreeSet<_> = fields.iter().map(|f| f.0).chain(NO_TEXT.iter().copied()).collect();
    assert_eq!(owned(&covered.into_iter().collect::<Vec<_>>()), owned(PHONE_WRITES), "say what text a new route takes");
    let kept: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM topics WHERE instr(name, char(27))) + (SELECT count(*) FROM threads WHERE instr(title, char(27)))").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(kept, 0);
    let (_, files) = env.call("GET", &format!("/api/topics/{job}/folder?dir=in"), None).await;
    assert_eq!(files, json!([]));
}

#[tokio::test]
async fn an_agents_proposal_makes_no_name_with_a_control_key() {
    let env = common::env().await;
    env.new_thread("job").await;
    let job = topic_id(&env, "job").await;
    for proposed in [json!({"verb": "propose-topic", "data": {"name": KEYS, "kind": "task"}}), json!({"verb": "propose-thread", "data": {"title": KEYS}})] {
        let card = item(&env, NewItem { topic_id: Some(job), body: Some(proposed.to_string()), ..card("proposal") }).await;
        let (s, v) = env.call("POST", &format!("/api/items/{card}/answer"), Some(json!({"choice": "accept"}))).await;
        assert_eq!(s, 400, "{proposed} {v}");
    }
}

#[tokio::test]
async fn a_phone_reads_no_hidden_file_of_a_topic() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    env.new_thread("job").await;
    let job = nier::db::topics::get_topic_by_name(&env.state.pool, "job").await.unwrap().unwrap().id;
    let repo = nier::services::topic_files::scratch_dir(&env.state.config, job).join("work/repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    for file in [".env", ".git/config", "notes.txt"] {
        std::fs::write(repo.join(file), "x").unwrap();
    }
    let raw = |file: &str| format!("/api/topics/{job}/folder/raw?path=work/repo/{file}");
    let preview = format!("/api/topics/{job}/folder/preview");
    for hidden in [".env", ".git/config", "%2Eenv"] {
        refused(&env, &cookie, "GET", &raw(hidden), json!(null)).await;
    }
    refused(&env, &cookie, "POST", &preview, json!({"path": "work/repo/.env"})).await;
    assert_eq!(as_phone(&env, &cookie, "GET", &raw("notes.txt"), json!(null)).await.0, 200);
    assert_eq!(as_phone(&env, &cookie, "POST", &preview, json!({"path": "work/repo/notes.txt"})).await.0, 200);
    assert_eq!(env.call("GET", &raw(".env"), None).await.0, 200, "the computer reads it");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(".env", repo.join("plain")).unwrap();
        std::os::unix::fs::symlink(".git", repo.join("shown")).unwrap();
        for link in ["plain", "shown/config"] {
            refused(&env, &cookie, "GET", &raw(link), json!(null)).await;
            refused(&env, &cookie, "POST", &preview, json!({"path": format!("work/repo/{link}")})).await;
            assert_eq!(env.call("GET", &raw(link), None).await.0, 200, "the computer follows {link}");
        }
    }
}

#[tokio::test]
async fn a_phone_does_not_stop_a_sub_agent() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    refused(&env, &cookie, "POST", "/api/subagents/1-run1/stop", json!({})).await;
}
