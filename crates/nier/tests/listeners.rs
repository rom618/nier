mod common;
use common::Env;
use common::phone::{HOST, URL, phone, phone_env, send};
use nier::db::listeners::{self as q, ListenerRow};
use nier::db::now_ms;
use nier::http::hook_port::HookPort;
use nier::services::listeners::{self, NewSignal, pasted};
use nier::services::stream::StreamMsg;
use nier::services::topic_change::{self, Change};
use serde_json::{Value, json};
use std::sync::Arc;

async fn env() -> Env {
    let mut env = common::env().await;
    env.state.hook_port = Arc::new(HookPort::new(0));
    env
}

struct Topic {
    id: i64,
    thread: i64,
}

async fn topic(env: &Env, name: &str) -> Topic {
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    Topic { id: v["id"].as_i64().unwrap(), thread: v["threads"][0]["id"].as_i64().unwrap() }
}

fn command() -> Value {
    json!({"name": "Status page", "source": "command", "target": "true", "every_min": 5, "effect": "prompt", "effect_text": "Say what changed.", "with_text": true})
}

fn webhook() -> Value {
    json!({"name": "Pipeline of main", "source": "webhook", "field": "action", "field_values": ["created"], "effect": "prompt", "effect_text": "Look at it.", "with_text": false})
}

fn hook(proof: &str) -> Value {
    with(webhook(), json!({"proof": proof}))
}

fn signed() -> Value {
    json!({"header": "X-Acme-Signature", "kind": "sha256", "text": "{time:X-Acme-Time}.{body}"})
}

fn file(env: &Env) -> Value {
    json!({"name": "Price list", "source": "file", "target": env.dir.path().join("prices.csv"), "effect": "command", "effect_text": "true", "with_text": false})
}

fn with(mut input: Value, patch: Value) -> Value {
    for (key, value) in patch.as_object().unwrap() {
        input[key] = value.clone();
    }
    input
}

async fn add(env: &Env, thread: i64, input: Value) -> Value {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/listeners"), Some(input)).await;
    assert_eq!(s, 200, "{v}");
    v
}

fn id(v: &Value) -> i64 {
    v["id"].as_i64().unwrap()
}

async fn listed(env: &Env, topic: i64) -> Vec<Value> {
    let (s, v) = env.call("GET", &format!("/api/topics/{topic}/listeners"), None).await;
    assert_eq!(s, 200, "{v}");
    v["listeners"].as_array().unwrap().clone()
}

async fn one(env: &Env, topic: i64, listener: i64) -> Value {
    listed(env, topic).await.into_iter().find(|l| l["id"] == listener).unwrap()
}

async fn switch(env: &Env, listener: i64, to: &str) -> Value {
    let (s, v) = env.call("POST", &format!("/api/listeners/{listener}/state"), Some(json!({"to": to}))).await;
    assert_eq!(s, 200, "{v}");
    v
}

async fn row(env: &Env, listener: i64) -> ListenerRow {
    q::get(&env.state.pool, listener).await.unwrap().unwrap()
}

async fn record(env: &Env, listener: i64, summary: &str, body: Option<&str>, delivery: Option<&str>) -> Option<i64> {
    let signal = NewSignal { summary: summary.into(), body: body.map(str::to_string), delivery: delivery.map(str::to_string) };
    listeners::record(&env.state, &row(env, listener).await, signal).await.unwrap()
}

async fn sql(env: &Env, statement: &str) -> Result<(), sqlx::Error> {
    sqlx::query(sqlx::AssertSqlSafe(statement.to_string())).execute(&env.state.pool).await.map(drop)
}

async fn number(env: &Env, query: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(query.to_string())).fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn a_listener_is_created_edited_listed_and_removed() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let by_command = add(&env, t.thread, with(command(), json!({"name": "  Status page  "}))).await;
    let by_file = add(&env, t.thread, file(&env)).await;
    let by_webhook = add(&env, t.thread, webhook()).await;
    let list = listed(&env, t.id).await;
    assert_eq!(list.iter().map(id).collect::<Vec<_>>(), [id(&by_command), id(&by_file), id(&by_webhook)]);
    assert_eq!(by_command["name"], "Status page");
    for v in &list {
        assert_eq!((&v["status"], &v["made_by"], &v["waiting"], &v["today"]["signals"]), (&json!("listening"), &json!("person"), &json!(0), &json!(0)), "{v}");
        assert!(v.get("seen").is_none() && v.get("secret_no").is_none());
    }
    assert!(by_command["next_check"].is_i64() && by_file["next_check"].is_i64() && by_webhook["next_check"].is_null());
    let hook_id = by_webhook["hook_id"].as_str().unwrap();
    assert!(hook_id.len() == 16 && hook_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(by_webhook["local_url"], format!("http://{}/hook/{hook_id}", env.state.config.http_addr));
    assert_eq!(by_webhook["field_values"], json!(["created"]));
    assert_eq!((&by_webhook["proof"], &by_webhook["check"], &by_webhook["secret_set"], &by_webhook["proof_seen"]), (&json!("given"), &Value::Null, &json!(false), &Value::Null));
    assert!(by_command["proof"].is_null() && by_file["proof"].is_null());
    let plain = add(&env, t.thread, with(webhook(), json!({"check": {"header": " X-Token ", "kind": "plain"}}))).await;
    assert_eq!(plain["check"], json!({"header": "X-Token", "kind": "plain", "text": null}));
    let by_hand = add(&env, t.thread, with(hook("pasted"), json!({"check": signed()}))).await;
    assert_eq!(by_hand["check"], signed());
    for extra in [plain, by_hand] {
        assert_eq!(env.call("DELETE", &format!("/api/listeners/{}", id(&extra)), None).await.0, 204);
    }

    let kept = id(&by_command);
    let path = format!("/api/listeners/{kept}");
    sql(&env, &format!("UPDATE listeners SET seen = 'old', next_check = 1, fails = 4, last_error = 'no' WHERE id = {kept}")).await.unwrap();
    let (s, v) = env.call("PUT", &path, Some(with(command(), json!({"effect_text": "Tell me."})))).await;
    assert_eq!((s.as_u16(), &v["effect_text"], &v["next_check"]), (200, &json!("Tell me."), &json!(1)), "{v}");
    assert!(v["agreed_at"].as_i64().unwrap() >= by_command["agreed_at"].as_i64().unwrap());
    assert_eq!(row(&env, kept).await.seen.as_deref(), Some("old"), "the same target keeps what was seen");
    env.call("PUT", &path, Some(with(command(), json!({"target": "false"})))).await;
    let after = row(&env, kept).await;
    assert!(after.seen.is_none() && after.next_check.unwrap() > 1 && after.fails == 4, "{after:?}");
    let (s, v) = env.call("PUT", &path, Some(webhook())).await;
    assert_eq!(s, 200, "{v}");
    let after = row(&env, kept).await;
    assert!(after.target.is_none() && after.every_min.is_none() && after.next_check.is_none() && after.last_error.is_none() && after.fails == 0 && after.hook_id.is_some(), "{after:?}");

    record(&env, kept, "answered", None, None).await.unwrap();
    assert_eq!(env.call("DELETE", &path, None).await.0, 204);
    assert_eq!(listed(&env, t.id).await.len(), 2);
    assert_eq!(number(&env, "SELECT count(*) FROM listener_signals").await + number(&env, "SELECT count(*) FROM listener_days").await, 0);
}

#[tokio::test]
async fn every_wrong_field_is_refused_by_its_name() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let secret = env.dir.path().join("secret");
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", secret.display())).unwrap();
    let cases = [
        (command(), json!({"name": " "}), "name:"),
        (command(), json!({"name": "x".repeat(61)}), "name:"),
        (command(), json!({"name": "two\nlines"}), "name:"),
        (command(), json!({"source": "mail"}), "source:"),
        (command(), json!({"target": "  "}), "target:"),
        (command(), json!({"target": null}), "target:"),
        (webhook(), json!({"target": "curl"}), "target:"),
        (file(&env), json!({"target": "prices.csv"}), "target:"),
        (file(&env), json!({"target": "~/prices.csv"}), "target:"),
        (file(&env), json!({"target": env.dir.path()}), "target:"),
        (file(&env), json!({"target": secret.join("prices.csv")}), "target:"),
        (command(), json!({"every_min": null}), "every_min:"),
        (command(), json!({"every_min": 2}), "every_min:"),
        (command(), json!({"every_min": "often"}), "every_min:"),
        (file(&env), json!({"every_min": 5}), "every_min:"),
        (command(), json!({"field": "a", "field_values": ["b"]}), "field:"),
        (webhook(), json!({"field": null}), "field:"),
        (webhook(), json!({"field_values": null}), "field_values:"),
        (webhook(), json!({"field_values": []}), "field_values:"),
        (webhook(), json!({"field_values": ["a", " "]}), "field_values:"),
        (command(), json!({"proof": "given"}), "proof:"),
        (file(&env), json!({"proof": "address"}), "proof:"),
        (webhook(), json!({"proof": "none"}), "proof:"),
        (command(), json!({"check": signed()}), "check:"),
        (file(&env), json!({"check": {"header": "X-Token", "kind": "plain"}}), "check:"),
        (hook("address"), json!({"check": signed()}), "check:"),
        (webhook(), json!({"check": {"header": "two words", "kind": "plain"}}), "check.header:"),
        (webhook(), json!({"check": {"header": "", "kind": "plain"}}), "check.header:"),
        (webhook(), json!({"check": {"header": "x".repeat(101), "kind": "plain"}}), "check.header:"),
        (webhook(), json!({"check": {"header": "X-Token", "kind": "md5"}}), "check.kind:"),
        (webhook(), json!({"check": {"header": "X-Token", "kind": "sha256"}}), "check.text:"),
        (webhook(), json!({"check": {"header": "X-Token", "kind": "sha1", "text": "{url}"}}), "check.text:"),
        (webhook(), json!({"check": {"header": "X-Token", "kind": "sha512", "text": format!("{{body}}{}", "x".repeat(195))}}), "check.text:"),
        (webhook(), json!({"check": {"header": "X-Token", "kind": "plain", "text": "{body}"}}), "check.text:"),
        (command(), json!({"effect": "mail"}), "effect:"),
        (command(), json!({"effect_text": " "}), "effect_text:"),
        (command(), json!({"effect_text": "x".repeat(4001)}), "effect_text:"),
    ];
    let path = format!("/api/threads/{}/listeners", t.thread);
    for (base, patch, field) in cases {
        let (s, v) = env.call("POST", &path, Some(with(base, patch.clone()))).await;
        assert_eq!(s, 400, "{patch}: {v}");
        assert!(v["error"].as_str().unwrap().contains(field), "{patch}: {v}");
    }
    let mut without = command();
    without.as_object_mut().unwrap().remove("with_text");
    let (s, v) = env.call("POST", &path, Some(without)).await;
    assert!(s == 400 && v["error"].as_str().unwrap().contains("with_text"), "{s} {v}");
    let kept = id(&add(&env, t.thread, command()).await);
    let (s, v) = env.call("PUT", &format!("/api/listeners/{kept}"), Some(with(command(), json!({"every_min": 7})))).await;
    assert!(s == 400 && v["error"].as_str().unwrap().starts_with("every_min:"), "{s} {v}");
    assert_eq!(row(&env, kept).await.every_min, Some(5));
    assert_eq!(listed(&env, t.id).await.len(), 1);
}

#[tokio::test]
async fn the_table_refuses_bad_rows() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let by_command = id(&add(&env, t.thread, command()).await);
    let by_file = id(&add(&env, t.thread, file(&env)).await);
    let by_webhook = id(&add(&env, t.thread, webhook()).await);
    let change = |listener: i64, set: &str| format!("UPDATE listeners SET {set} WHERE id = {listener}");
    for set in ["name = ''", "source = 'mail'", "every_min = NULL", "every_min = 2", "target = NULL", "hook_id = 'x'", "field = 'a'", "held_by = 'person'", "off_by = 'other'", "made_by = 'other'", "effect = 'mail'", "effect_text = ''", "thread_id = 999999", "proof = 'given'", "check_header = 'x'", "check_header = 'x', check_kind = 'plain'"] {
        assert!(sql(&env, &change(by_command, set)).await.is_err(), "command: {set}");
    }
    for set in ["check_header = 'x'", "check_header = 'x', check_kind = 'plain'", "proof = 'given'"] {
        assert!(sql(&env, &change(by_file, set)).await.is_err(), "file: {set}");
    }
    let broken = [
        "proof = NULL",
        "proof = 'none'",
        "check_header = 'x'",
        "check_kind = 'plain'",
        "check_header = 'x', check_kind = 'md5', check_text = '{body}'",
        "check_header = 'x', check_kind = 'sha256'",
        "check_header = 'x', check_kind = 'plain', check_text = '{body}'",
        "check_text = '{body}'",
        "proof = 'address', check_header = 'x', check_kind = 'plain'",
    ];
    for set in broken {
        assert!(sql(&env, &change(by_webhook, set)).await.is_err(), "webhook: {set}");
    }
    sql(&env, &change(by_webhook, "proof = 'pasted', check_header = 'x', check_kind = 'ed25519', check_text = '{body}'")).await.unwrap();
    let signal = |state: &str| format!("INSERT INTO listener_signals (listener_id, ts, delivery, summary, state) VALUES ({by_command}, 1, 'd', 's', '{state}')");
    assert!(sql(&env, &signal("lost")).await.is_err());
    sql(&env, &signal("waiting")).await.unwrap();
    assert!(sql(&env, &signal("waiting")).await.is_err(), "a delivery is stored once");
}

#[tokio::test]
async fn each_route_refuses_what_it_cannot_do() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let by_command = id(&add(&env, t.thread, command()).await);
    let by_webhook = id(&add(&env, t.thread, webhook()).await);
    for (method, path, body) in [
        ("GET", "/api/topics/999/listeners".to_string(), None),
        ("POST", "/api/threads/999/listeners".to_string(), Some(command())),
        ("PUT", "/api/listeners/999".to_string(), Some(command())),
        ("POST", "/api/listeners/999/state".to_string(), Some(json!({"to": "on"}))),
        ("POST", "/api/listeners/999/check".to_string(), None),
        ("GET", "/api/listeners/999/signals".to_string(), None),
        ("DELETE", "/api/listeners/999".to_string(), None),
        ("GET", "/api/listeners/999/secret".to_string(), None),
        ("POST", "/api/listeners/999/secret".to_string(), None),
        ("PUT", "/api/listeners/999/secret".to_string(), Some(json!({"secret": "x"}))),
    ] {
        assert_eq!(env.call(method, &path, body).await.0, 404, "{method} {path}");
    }
    assert_eq!(env.call("POST", &format!("/api/listeners/{by_command}/state"), Some(json!({"to": "pause"}))).await.0, 400);
    assert_eq!(env.call("GET", &format!("/api/listeners/{by_command}/secret"), None).await.0, 409);
    assert_eq!(env.call("POST", &format!("/api/listeners/{by_command}/secret"), None).await.0, 409);
    assert_eq!(row(&env, by_command).await.secret_no, 1);
    let pasting = id(&add(&env, t.thread, hook("pasted")).await);
    for other in [by_command, by_webhook] {
        assert_eq!(env.call("PUT", &format!("/api/listeners/{other}/secret"), Some(json!({"secret": "x"}))).await.0, 409, "{other}");
    }
    assert_eq!(env.call("POST", &format!("/api/listeners/{pasting}/secret"), None).await.0, 409);
    assert_eq!(row(&env, pasting).await.secret_no, 1);
    for body in [json!({"secret": "  "}), json!({"secret": "x".repeat(4097)}), json!({"secret": 424242}), json!("424242"), json!({})] {
        let (s, v) = env.call("PUT", &format!("/api/listeners/{pasting}/secret"), Some(body.clone())).await;
        assert_eq!(s, 400, "{body}: {v}");
        assert_eq!(v["error"], "secret: a text of 1 to 4096 characters");
    }
    assert!(!env.state.config.hook_secrets_path().exists());
    assert_eq!(env.call("POST", &format!("/api/listeners/{by_webhook}/check"), None).await.0, 409);
    switch(&env, by_command, "off").await;
    assert_eq!(env.call("POST", &format!("/api/listeners/{by_command}/check"), None).await.0, 409);
    switch(&env, by_command, "on").await;
    assert_eq!(env.call("POST", &format!("/api/listeners/{by_command}/check"), None).await.0, 200);
    assert_eq!(env.call("POST", &format!("/api/topics/{}/archive", t.id), None).await.0, 200);
    assert_eq!(env.call("POST", &format!("/api/threads/{}/listeners", t.thread), Some(command())).await.0, 409);
}

#[tokio::test]
async fn the_outside_address_is_https_alone_and_shows_in_the_links() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    add(&env, t.thread, webhook()).await;
    for url in ["http://hooks.example.com", "https://hooks.example.com?a=1", "https://user@example.com", "https://hooks.example.com/#x", "https://", "hooks.example.com", "https://hooks.example.com /x"] {
        let (s, v) = env.call("PUT", "/api/hook-address", Some(json!({"url": url}))).await;
        assert_eq!(s, 400, "{url}: {v}");
    }
    let (s, v) = env.call("GET", "/api/hook-address", None).await;
    assert_eq!((s.as_u16(), &v["url"], &v["port"]), (200, &Value::Null, &json!(0)), "{v}");
    let (s, v) = env.call("PUT", "/api/hook-address", Some(json!({"url": "https://hooks.example.com/nier/"}))).await;
    assert_eq!((s.as_u16(), &v["url"]), (200, &json!("https://hooks.example.com/nier")), "{v}");
    let shown = &listed(&env, t.id).await[0];
    assert_eq!(shown["outside_url"], format!("https://hooks.example.com/nier/hook/{}", shown["hook_id"].as_str().unwrap()));
    assert_eq!(env.call("DELETE", "/api/hook-address", None).await.0, 204);
    assert!(env.call("GET", "/api/hook-address", None).await.1["url"].is_null());
    assert!(listed(&env, t.id).await[0]["outside_url"].is_null());
}

#[tokio::test]
async fn the_status_is_the_first_that_matches() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, command()).await);
    record(&env, kept, "answered", None, None).await.unwrap();
    assert_eq!(one(&env, t.id, kept).await["status"], "listening");
    env.state.wake_failures.lock().unwrap().insert(t.thread, now_ms());
    let v = one(&env, t.id, kept).await;
    assert_eq!((&v["status"], &v["waiting"]), (&json!("waiting"), &json!(1)), "{v}");
    assert!(v["reason"].as_str().unwrap().starts_with("The last send failed"));
    env.state.wake_failures.lock().unwrap().clear();
    sql(&env, "UPDATE listener_signals SET state = 'sending'").await.unwrap();
    assert_eq!(one(&env, t.id, kept).await["status"], "running");
    sql(&env, &format!("UPDATE listeners SET fails = 3 WHERE id = {kept}")).await.unwrap();
    assert_eq!(one(&env, t.id, kept).await["status"], "failing");
    let v = switch(&env, kept, "hold").await;
    assert_eq!((&v["status"], &v["held_by"], &v["reason"]), (&json!("on_hold"), &json!("person"), &Value::Null), "{v}");
    assert_eq!(env.call("POST", &format!("/api/threads/{}/pause", t.thread), None).await.0, 200);
    assert_eq!(one(&env, t.id, kept).await["status"], "topic_paused");
    let v = switch(&env, kept, "off").await;
    assert_eq!((&v["status"], &v["off_by"], &v["next_check"]), (&json!("off"), &json!("person"), &Value::Null), "{v}");
    let v = switch(&env, kept, "on").await;
    assert!(v["off_by"].is_null() && v["held_by"].is_null() && v["held_at"].is_null() && v["next_check"].is_i64(), "{v}");
    assert_eq!(env.call("POST", &format!("/api/threads/{}/resume", t.thread), None).await.0, 200);
    sql(&env, &format!("UPDATE listeners SET fails = 0, effect = 'command' WHERE id = {kept}")).await.unwrap();
    sql(&env, "UPDATE listener_signals SET state = 'failed'").await.unwrap();
    assert_eq!(one(&env, t.id, kept).await["status"], "failing");
}

#[tokio::test]
async fn a_site_secret_is_awaited_after_off_and_paused_and_before_hold() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, hook("pasted")).await);
    assert_eq!(one(&env, t.id, kept).await["status"], "needs_secret");
    assert_eq!(switch(&env, kept, "hold").await["status"], "needs_secret");
    assert_eq!(env.call("POST", &format!("/api/threads/{}/pause", t.thread), None).await.0, 200);
    assert_eq!(one(&env, t.id, kept).await["status"], "topic_paused");
    assert_eq!(switch(&env, kept, "off").await["status"], "off");
    assert_eq!(env.call("POST", &format!("/api/threads/{}/resume", t.thread), None).await.0, 200);
    assert_eq!(switch(&env, kept, "hold").await["status"], "needs_secret");
    let (s, v) = env.call("PUT", &format!("/api/listeners/{kept}/secret"), Some(json!({"secret": "from-the-person"}))).await;
    assert_eq!((s.as_u16(), &v["status"], &v["secret_set"]), (200, &json!("on_hold"), &json!(true)), "{v}");
}

#[tokio::test]
async fn a_recorded_signal_is_counted_told_once_and_kept_redacted_and_cut() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, webhook()).await);
    let private = env.dir.path().join("secret");
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", private.display())).unwrap();
    let mut stream = env.state.bus.subscribe();
    let body = format!("see {} {}", private.join("key").display(), "é".repeat(70_000));
    let first = record(&env, kept, "action = created", Some(&body), Some("delivery-1")).await.unwrap();
    assert!(matches!(stream.try_recv(), Ok(StreamMsg::Listeners { topic_id }) if topic_id == t.id));
    assert_eq!(record(&env, kept, "action = created", Some("again"), Some("delivery-1")).await, None);
    assert!(stream.try_recv().is_err());
    let v = one(&env, t.id, kept).await;
    assert_eq!((&v["waiting"], &v["today"]["signals"], &v["last_signal"]["summary"]), (&json!(1), &json!(1), &json!("action = created")), "{v}");
    let stored: String = sqlx::query_scalar("SELECT body FROM listener_signals WHERE id = ?").bind(first).fetch_one(&env.state.pool).await.unwrap();
    assert!(stored.starts_with("see [private] ") && stored.ends_with("\n[cut]") && stored.chars().count() == 64_000 + 6);

    for n in 0..59 {
        record(&env, kept, &format!("n{n}"), None, None).await.unwrap();
    }
    let (s, v) = env.call("GET", &format!("/api/listeners/{kept}/signals"), None).await;
    let page = v["signals"].as_array().unwrap();
    assert_eq!((s.as_u16(), page.len(), &page[0]["summary"]), (200, 50, &json!("n58")), "{v}");
    let (_, v) = env.call("GET", &format!("/api/listeners/{kept}/signals?before={}", page[49]["id"]), None).await;
    let older = v["signals"].as_array().unwrap();
    assert_eq!((older.len(), older[9]["body"].as_str().unwrap().chars().count()), (10, 4_000 + 6));
}

#[tokio::test]
async fn used_signals_are_cut_after_a_day_and_dropped_after_thirty() {
    const DAY: i64 = 24 * 3600 * 1000;
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, command()).await);
    let long = "x".repeat(5_000);
    for _ in 0..3 {
        record(&env, kept, "answered", Some(&long), None).await.unwrap();
    }
    let first = number(&env, "SELECT min(id) FROM listener_signals").await;
    let now = now_ms();
    sql(&env, &format!("UPDATE listener_signals SET state = 'sent', acted_at = {now} WHERE id > {first}")).await.unwrap();
    sql(&env, &format!("UPDATE listener_signals SET ts = {} WHERE id = {first}", now - 40 * DAY)).await.unwrap();
    let lengths = "SELECT sum(length(body)) FROM listener_signals";
    listeners::prune(&env.state, now).await.unwrap();
    assert_eq!(number(&env, lengths).await, 15_000, "waiting and freshly used text stays whole");
    listeners::prune(&env.state, now + 2 * DAY).await.unwrap();
    listeners::prune(&env.state, now + 2 * DAY).await.unwrap();
    assert_eq!(number(&env, lengths).await, 5_000 + 2 * 4_006);
    listeners::prune(&env.state, now + 31 * DAY).await.unwrap();
    assert_eq!(number(&env, "SELECT count(*) FROM listener_signals").await, 1, "a waiting signal is never dropped for its age");
    assert_eq!(number(&env, "SELECT count(*) FROM listener_days").await, 0);
}

#[tokio::test]
async fn a_listener_follows_its_conversation_to_another_topic_and_back() {
    let env = env().await;
    let (status, area) = env.call("POST", "/api/topics", Some(json!({"name": "alpha", "kind": "area"}))).await;
    assert_eq!(status, 200, "{area}");
    let area = area["id"].as_i64().unwrap();
    let b = topic(&env, "beta").await;
    let kept = id(&add(&env, b.thread, command()).await);
    let out = topic_change::apply(&env.state, b.id, Change::ThreadOf { area, thread_name: None }, "user", None, false).await.unwrap();
    assert_eq!(listed(&env, area).await.iter().map(id).collect::<Vec<_>>(), [kept]);
    assert!(listed(&env, b.id).await.is_empty());
    sql(&env, "UPDATE sort_applied SET before_json = json_remove(before_json, '$.threads[0].listeners')").await.unwrap();
    undo(&env, out.id.unwrap()).await;
    assert_eq!(listed(&env, b.id).await.iter().map(id).collect::<Vec<_>>(), [kept]);
    assert!(listed(&env, area).await.is_empty());

    let c = topic(&env, "gamma").await;
    record(&env, kept, "before the merge", None, None).await.unwrap();
    switch(&env, kept, "hold").await;
    let out = topic_change::apply(&env.state, b.id, Change::MergeInto(c.id), "user", None, false).await.unwrap();
    let moved = one(&env, c.id, kept).await;
    assert_eq!((&moved["thread_id"], &moved["status"], &moved["waiting"]), (&json!(c.thread), &json!("on_hold"), &json!(1)), "{moved}");
    assert!(listed(&env, b.id).await.is_empty());
    let added = id(&add(&env, c.thread, command()).await);
    record(&env, kept, "after the merge", None, None).await.unwrap();
    undo(&env, out.id.unwrap()).await;
    let back = one(&env, b.id, kept).await;
    assert_eq!((&back["thread_id"], &back["status"], &back["waiting"]), (&json!(b.thread), &json!("on_hold"), &json!(2)), "{back}");
    assert_eq!(listed(&env, c.id).await.iter().map(id).collect::<Vec<_>>(), [added]);
}

async fn undo(env: &Env, applied: i64) {
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{applied}/undo"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn the_read_only_copy_holds_nothing_of_a_private_topic() {
    let env = env().await;
    let open = topic(&env, "open").await;
    let diary = topic(&env, "diary").await;
    let shown = id(&add(&env, open.thread, command()).await);
    let hidden = id(&add(&env, diary.thread, with(command(), json!({"name": "diarywatch", "effect_text": "diarywords"}))).await);
    record(&env, shown, "answered", None, None).await.unwrap();
    record(&env, hidden, "diarysummary", Some("diarybody"), None).await.unwrap();
    sql(&env, &format!("UPDATE topics SET private = 1 WHERE id = {}", diary.id)).await.unwrap();
    let copy = env.dir.path().join("copy.db");
    nier::db::vacuum_into(&env.state.config.db_path, &copy).await.unwrap();
    nier::db::scrub_for_mirror(&copy, "[private]").await.unwrap();
    let raw = std::fs::read(&copy).unwrap();
    assert!(!raw.windows(5).any(|w| w == b"diary"));
    let pool = nier::db::connect_mirror(&copy, &Default::default()).await.unwrap();
    for (table, column) in [("listeners", "id"), ("listener_signals", "listener_id"), ("listener_days", "listener_id")] {
        let ids: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {column} FROM {table}"))).fetch_all(&pool).await.unwrap();
        assert_eq!(ids, [shown], "{table}");
    }
}

#[tokio::test]
async fn beyond_a_thousand_rows_the_oldest_go_and_are_counted() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, command()).await);
    for n in 0..1_001 {
        record(&env, kept, &format!("n{n}"), None, None).await.unwrap();
    }
    let v = one(&env, t.id, kept).await;
    assert_eq!((&v["waiting"], &v["lost"], &v["today"]["signals"]), (&json!(1000), &json!(1), &json!(1001)), "{v}");
    assert_eq!(number(&env, "SELECT count(*) FROM listener_signals WHERE summary = 'n0'").await, 0);
}

#[derive(Clone, Default)]
struct Lines(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn every_stored_text(env: &Env) -> String {
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations'").fetch_all(&env.state.pool).await.unwrap();
    let mut out = String::new();
    for table in tables {
        let columns: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT name FROM pragma_table_info('{table}')"))).fetch_all(&env.state.pool).await.unwrap();
        let all = columns.iter().map(|c| format!("COALESCE(CAST(\"{c}\" AS TEXT), '')")).collect::<Vec<_>>().join(" || '|' || ");
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {all} FROM \"{table}\""))).fetch_all(&env.state.pool).await.unwrap();
        out.push_str(&rows.join("\n"));
    }
    out
}

async fn shown(env: &Env, method: &str, listener: i64) -> (String, Option<String>) {
    let (s, v) = env.call(method, &format!("/api/listeners/{listener}/secret"), None).await;
    assert_eq!(s, 200, "{v}");
    (v["address"].as_str().unwrap().to_string(), v["secret"].as_str().map(str::to_string))
}

async fn paste(env: &Env, listener: i64, secret: &str) -> Value {
    let (s, v) = env.call("PUT", &format!("/api/listeners/{listener}/secret"), Some(json!({"secret": secret}))).await;
    assert_eq!(s, 200, "{v}");
    v
}

fn hmac(env: &Env, text: &str) -> String {
    let key = std::fs::read_to_string(env.state.config.hook_key_path()).unwrap();
    hex::encode(ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.trim().as_bytes()), text.as_bytes()))
}

#[tokio::test]
async fn each_proof_shows_the_address_and_the_secret_it_needs() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let given = id(&add(&env, t.thread, hook("given")).await);
    let pasting = id(&add(&env, t.thread, hook("pasted")).await);
    let by_address = add(&env, t.thread, hook("address")).await;
    assert!(by_address["local_url"].is_null() && by_address["outside_url"].is_null(), "{by_address}");
    let by_address = id(&by_address);
    let local = format!("http://{}/hook/", env.state.config.http_addr);

    let hook_id = row(&env, given).await.hook_id.unwrap();
    let (address, secret) = shown(&env, "GET", given).await;
    assert_eq!(address, format!("{local}{hook_id}"));
    assert_eq!(secret.as_deref(), Some(hmac(&env, &format!("hook:{hook_id}:1")).as_str()));
    assert_eq!(shown(&env, "GET", given).await.1, secret);
    let renewed = shown(&env, "POST", given).await.1;
    assert_eq!(renewed.as_deref(), Some(hmac(&env, &format!("hook:{hook_id}:2")).as_str()));
    assert_ne!(renewed, secret);

    let hook_id = row(&env, by_address).await.hook_id.unwrap();
    let token = |no: i64| hmac(&env, &format!("address:{hook_id}:{no}"))[..32].to_string();
    assert_eq!(shown(&env, "GET", by_address).await, (format!("{local}{hook_id}/{}", token(1)), None));
    assert_eq!(env.call("PUT", "/api/hook-address", Some(json!({"url": "https://hooks.example.com"}))).await.0, 200);
    assert_eq!(shown(&env, "POST", by_address).await, (format!("https://hooks.example.com/hook/{hook_id}/{}", token(2)), None));
    assert!(one(&env, t.id, by_address).await["outside_url"].is_null());

    assert_eq!(shown(&env, "GET", pasting).await.1, None);
    let v = paste(&env, pasting, "  from-the-person  ").await;
    assert_eq!((&v["secret_set"], &v["status"]), (&json!(true), &json!("listening")), "{v}");
    let hook_id = row(&env, pasting).await.hook_id.unwrap();
    assert_eq!(pasted::get(&env.state, &hook_id).unwrap().unwrap().secret, "from-the-person");
    assert_eq!(shown(&env, "GET", pasting).await.1, None, "a pasted secret is not shown again");
    pasted::put(&env.state, &hook_id, "from-the-site", true).unwrap();
    assert_eq!(shown(&env, "GET", pasting).await.1.as_deref(), Some("from-the-site"));
    paste(&env, pasting, "from-the-person").await;
    assert_eq!(shown(&env, "GET", pasting).await.1, None);
}

#[tokio::test]
async fn what_proved_itself_is_forgotten_with_a_new_secret_or_another_way() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, hook("given")).await);
    let path = format!("/api/listeners/{kept}");
    let proved = || async {
        sql(&env, &format!("UPDATE listeners SET proof_seen = 'x-signature' WHERE id = {kept}")).await.unwrap();
    };
    let seen = || async { row(&env, kept).await.proof_seen };

    proved().await;
    env.call("PUT", &path, Some(with(hook("given"), json!({"name": "Renamed"})))).await;
    assert_eq!(seen().await.as_deref(), Some("x-signature"), "the same way keeps it");
    shown(&env, "POST", kept).await;
    assert_eq!(seen().await, None, "a new secret");
    for (input, why) in [(with(hook("given"), json!({"check": signed()})), "a check"), (hook("given"), "no check"), (hook("pasted"), "another proof"), (command(), "another source")] {
        proved().await;
        assert_eq!(env.call("PUT", &path, Some(input)).await.0, 200, "{why}");
        assert_eq!(seen().await, None, "{why}");
    }
    env.call("PUT", &path, Some(hook("pasted"))).await;
    proved().await;
    paste(&env, kept, "new-one").await;
    assert_eq!(seen().await, None, "a newly pasted secret");
}

#[tokio::test]
async fn a_pasted_secret_goes_with_its_way_or_its_listener() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let stays = id(&add(&env, t.thread, hook("pasted")).await);
    paste(&env, stays, "stays").await;
    let file = || std::fs::read_to_string(env.state.config.hook_secrets_path()).unwrap();
    for (input, why) in [(Some(hook("given")), "another proof"), (Some(command()), "another source"), (None, "removed")] {
        let kept = id(&add(&env, t.thread, hook("pasted")).await);
        paste(&env, kept, "goes").await;
        let path = format!("/api/listeners/{kept}");
        env.call("PUT", &path, Some(with(hook("pasted"), json!({"name": "Renamed"})))).await;
        assert!(file().contains("goes"), "{why}: the same proof keeps it");
        match input {
            Some(input) => assert_eq!(env.call("PUT", &path, Some(input)).await.0, 200, "{why}"),
            None => assert_eq!(env.call("DELETE", &path, None).await.0, 204, "{why}"),
        }
        assert!(!file().contains("goes") && file().contains("stays"), "{why}: {}", file());
    }
}

#[tokio::test]
async fn no_secret_is_in_a_row_log_line_stream_message_or_list() {
    let env = env().await;
    let lines = Lines::default();
    let writer = lines.clone();
    let _logged = tracing::subscriber::set_default(tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(move || writer.clone()).finish());
    let mut stream = env.state.bus.subscribe();
    let t = topic(&env, "shop").await;
    let given = id(&add(&env, t.thread, hook("given")).await);
    let pasting = id(&add(&env, t.thread, hook("pasted")).await);
    let by_address = id(&add(&env, t.thread, hook("address")).await);

    let mut secrets = vec!["pasted-by-hand-7f3a".to_string(), "sent-wrongly-9c1d".to_string()];
    secrets.extend(shown(&env, "GET", given).await.1);
    secrets.extend(shown(&env, "POST", given).await.1);
    paste(&env, pasting, "pasted-by-hand-7f3a").await;
    let (refused, said_back) = env.call("PUT", &format!("/api/listeners/{pasting}/secret"), Some(json!("sent-wrongly-9c1d"))).await;
    for method in ["GET", "POST"] {
        let address = shown(&env, method, by_address).await.0;
        let (_, path) = address.split_once("/hook/").unwrap();
        secrets.push(path.split_once('/').unwrap().1.to_string());
        env.call(if method == "GET" { "GET" } else { "POST" }, &format!("/hook/{path}"), None).await;
    }
    secrets.push(std::fs::read_to_string(env.state.config.hook_key_path()).unwrap().trim().to_string());
    record(&env, given, "answered", None, None).await.unwrap();
    tracing::info!("logs are captured");

    let said: Vec<String> = std::iter::from_fn(|| stream.try_recv().ok()).map(|m| serde_json::to_string(&m).unwrap()).collect();
    let list = serde_json::to_string(&listed(&env, t.id).await).unwrap();
    let (_, signals) = env.call("GET", &format!("/api/listeners/{given}/signals"), None).await;
    let logged = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("logs are captured") && !said.is_empty() && secrets.len() == 7, "{secrets:?}");
    let places = [("rows", every_stored_text(&env).await), ("logs", logged), ("stream", said.join("\n")), ("list", list), ("signals", signals.to_string())];
    for (place, text) in places {
        for secret in &secrets {
            assert!(secret.len() >= 16 && !text.contains(secret), "{place} holds {secret}");
        }
    }
    assert!(refused == 400 && !said_back.to_string().contains("sent-wrongly"), "{said_back}");
}

#[tokio::test]
async fn the_secret_files_are_private_and_denied_to_agents() {
    let env = env().await;
    let t = topic(&env, "shop").await;
    let given = id(&add(&env, t.thread, hook("given")).await);
    let pasting = id(&add(&env, t.thread, hook("pasted")).await);
    let beside = |name| env.state.config.client_token_path.with_file_name(name);
    let files = [env.state.config.hook_key_path(), env.state.config.hook_secrets_path()];
    assert_eq!(files, [beside("hook-key"), beside("hook-secrets.json")]);
    assert!(!files[0].exists() && !files[1].exists(), "made at their first use");
    shown(&env, "GET", given).await;
    paste(&env, pasting, "first").await;
    paste(&env, pasting, "second").await;
    let secrets = env.state.config.secret_files();
    let rules = nier::engine::claude_code::adapter::secret_deny_rules(&secrets, None);
    for file in &files {
        assert!(nier::platform::files::is_private(file).unwrap(), "{}", file.display());
        assert!(secrets.contains(file), "{}", file.display());
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(rules.iter().any(|r| r.starts_with("Read(") && r.contains(&name)), "{name}: {rules:?}");
    }
    let left: Vec<String> = std::fs::read_dir(files[0].parent().unwrap()).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("hook-")).collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[tokio::test]
async fn a_read_only_view_gets_no_secret() {
    let mut env = common::env_with(|c| c.gate_secret = Some("gate-secret-0123456789abcdef".into())).await;
    env.state.hook_port = Arc::new(HookPort::new(0));
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, webhook()).await);
    let gate = [("x-nier-gate", "gate-secret-0123456789abcdef")];
    assert_eq!(env.call_with("GET", &format!("/api/topics/{}/listeners", t.id), None, &gate).await.0, 200);
    let (s, v) = env.call_with("GET", &format!("/api/listeners/{kept}/secret"), None, &gate).await;
    assert_eq!(s, 403, "{v}");
    assert!(v.get("secret").is_none());
}

#[tokio::test]
async fn a_limited_phone_reads_listeners_and_gets_no_secret_or_address() {
    let mut env = phone_env().await;
    env.state.hook_port = Arc::new(HookPort::new(0));
    let t = topic(&env, "shop").await;
    let kept = id(&add(&env, t.thread, webhook()).await);
    let cookie = phone(&env).await;
    let headers = [("cookie", cookie.as_str()), ("host", HOST), ("origin", URL)];
    for path in [format!("/api/topics/{}/listeners", t.id), format!("/api/listeners/{kept}/signals")] {
        assert_eq!(send(&env, "GET", &path, None, &headers).await.0, 200, "{path}");
    }
    for (method, path, body) in [
        ("GET", format!("/api/listeners/{kept}/secret"), None),
        ("POST", format!("/api/listeners/{kept}/secret"), None),
        ("PUT", format!("/api/listeners/{kept}/secret"), Some(json!({"secret": "x"}))),
        ("GET", "/api/hook-address".to_string(), None),
        ("PUT", "/api/hook-address".to_string(), Some(json!({"url": "https://hooks.example.com"}))),
        ("DELETE", "/api/hook-address".to_string(), None),
    ] {
        let (s, _, v) = send(&env, method, &path, body, &headers).await;
        assert_eq!((s.as_u16(), &v["error"]), (403, &json!("computer-only")), "{method} {path}: {v}");
    }
    assert_eq!(row(&env, kept).await.secret_no, 1);
}
