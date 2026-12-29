mod common;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::phone::{HOST, PHONE_AT, URL, connect_from, pair_code, phone, phone_env, phone_from, send};
use common::{CLIENT_TOKEN, Env};
use http_body_util::BodyExt;
use nier::services::peer::{Device, Tailnet};
use nier::services::auth;
use nier::services::peer::{Peer, Verdict};
use nier::services::stream::StreamMsg;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;
use tower::ServiceExt;

// Tailscale-range fixtures are split: bin/check-public refuses them written whole.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

async fn connect(env: &Env, code: &str) -> (StatusCode, Option<String>) {
    connect_from(env, code, &[]).await
}

async fn get_as(env: &Env, cookie: &str) -> StatusCode {
    env.call_with("GET", "/api/topics", None, &[("cookie", cookie)]).await.0
}

async fn phone_ids(env: &Env) -> Vec<i64> {
    let (s, v) = env.call("GET", "/api/phones", None).await;
    assert_eq!(s, 200);
    v["phones"].as_array().unwrap().iter().map(|p| p["id"].as_i64().unwrap()).collect()
}

async fn pass(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

#[tokio::test]
async fn a_code_connects_one_phone_once_and_its_key_is_not_stored() {
    let env = phone_env().await;
    let before = nier::db::now_ms();
    let (s, v) = env.call("POST", "/api/phones/pair", None).await;
    assert_eq!(s, 200);
    let url = v["url"].as_str().unwrap();
    let code = url.strip_prefix(&format!("{URL}/#pair=")).unwrap().to_string();
    assert!(code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()), "128 bits in hex");
    assert!(v["svg"].as_str().unwrap().contains("<svg"));
    let left = v["expires"].as_i64().unwrap() - before;
    assert!((300_000..=360_000).contains(&left), "{left}");

    let (s, cookie) = connect(&env, &code).await;
    assert_eq!(s, 204);
    let cookie = cookie.unwrap();
    for part in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/", "Max-Age=7776000"] {
        assert!(cookie.split("; ").any(|p| p == part), "the cookie lacks {part}");
    }
    let (name, key) = cookie.split(';').next().unwrap().split_once('=').unwrap();
    assert_eq!((name, key.len()), ("nier_phone", 64));
    assert_eq!(get_as(&env, &format!("nier_phone={key}")).await, 200);
    assert_eq!(get_as(&env, "nier_phone=forged").await, 401);

    let row: (String, String, String) = sqlx::query_as("SELECT name, key_hash, rights FROM phones").fetch_one(&env.state.pool).await.unwrap();
    assert!(row.1 == auth::hash(key) && row.1 != key, "only the hash is stored");
    assert_eq!((row.0.as_str(), row.2.as_str()), ("Phone", "phone"));

    let (s, cookie) = connect(&env, &code).await;
    assert_eq!((s.as_u16(), cookie), (401, None), "a code works once");
    assert_eq!(phone_ids(&env).await.len(), 1);
}

#[tokio::test]
async fn a_code_expires_after_five_minutes_and_a_new_one_replaces_it() {
    let env = phone_env().await;
    let code = pair_code(&env).await;
    pass(301).await;
    assert_eq!(connect(&env, &code).await.0, 401);

    let code = pair_code(&env).await;
    pass(240).await;
    assert_eq!(connect(&env, &code).await.0, 204);

    let old = pair_code(&env).await;
    let new = pair_code(&env).await;
    assert_eq!(connect(&env, &old).await.0, 401);
    assert_eq!(connect(&env, &"0".repeat(32)).await.0, 401);
    let (s, _, _) = send(&env, "POST", "/auth/phone", Some(json!({"code": new, "name": "  "})), &[]).await;
    assert_eq!(s, 400);
    assert_eq!(connect(&env, &new).await.0, 204, "a wrong code or an empty name does not spend it");
}

#[tokio::test]
async fn only_the_computers_own_key_adds_lists_and_removes_phones() {
    let env = common::env_with(|c| {
        c.phone_url = Some(URL.into());
        c.gate_secret = Some("gate-secret-0123456789abcdef".into());
    })
    .await;
    let cookie = phone(&env).await;
    let id = phone_ids(&env).await[0];
    let remove = format!("/api/phones/{id}");
    let routes = [("POST", "/api/phones/pair"), ("GET", "/api/phones"), ("DELETE", remove.as_str())];
    for (method, path) in routes {
        let (s, _, v) = send(&env, method, path, None, &[("cookie", &cookie), ("host", HOST), ("origin", URL)]).await;
        assert_eq!(s, 403, "a phone on {method} {path}");
        assert_eq!(v["error"], "computer-only");
        let (s, _) = env.call_with(method, path, None, &[("x-nier-gate", "gate-secret-0123456789abcdef")]).await;
        assert_eq!(s, 403, "the gate on {method} {path}");
        let agent = Some(Peer::fixed(Verdict::Agent { pid: 4242, pane_comm: "claude".into() }));
        let (s, v) = env.call_from(method, path, None, &[("x-nier-client", CLIENT_TOKEN)], agent).await;
        assert_eq!(s, 403, "an agent on {method} {path}");
        assert!(v.to_string().contains("agent's process"));
        let (s, _) = env.call_with(method, path, None, &[]).await;
        assert_eq!(s, 401, "nobody on {method} {path}");
    }
    assert_eq!(phone_ids(&env).await, [id]);
}

async fn open_stream(env: &Env, header: (&str, &str)) -> Body {
    let req = Request::builder().uri("/api/stream").header(header.0, header.1).body(Body::empty()).unwrap();
    let res = env.app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    let mut body = res.into_body();
    assert!(next_text(&mut body).await.unwrap().contains("event: hello"));
    body
}

async fn next_text(body: &mut Body) -> Option<String> {
    let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.expect("no frame and no end within 5 s")?;
    Some(String::from_utf8_lossy(frame.unwrap().data_ref().unwrap()).into_owned())
}

#[tokio::test]
async fn removing_a_phone_refuses_its_next_request_and_closes_its_open_stream() {
    let env = phone_env().await;
    let (gone, kept) = (phone(&env).await, phone(&env).await);
    let id = phone_ids(&env).await[0];
    let mut streams = [open_stream(&env, ("cookie", &gone)).await, open_stream(&env, ("cookie", &kept)).await, open_stream(&env, ("x-nier-client", CLIENT_TOKEN)).await];
    env.state.bus.send(StreamMsg::Topics);
    for s in &mut streams {
        assert!(next_text(s).await.unwrap().contains("event: topics"));
    }

    let (s, _) = env.call("DELETE", &format!("/api/phones/{id}"), None).await;
    assert_eq!(s, 204);
    env.state.bus.send(StreamMsg::Topics);
    let [removed, other, computer] = &mut streams;
    assert_eq!(next_text(removed).await, None, "the removed phone's stream ends");
    assert!(next_text(other).await.unwrap().contains("event: topics"));
    assert!(next_text(computer).await.unwrap().contains("event: topics"));
    assert_eq!(get_as(&env, &gone).await, 401);
    assert_eq!(get_as(&env, &kept).await, 200);
    assert_eq!(phone_ids(&env).await.len(), 1);
    let (s, _) = env.call("DELETE", &format!("/api/phones/{id}"), None).await;
    assert_eq!(s, 404);
    assert!(nier::services::phones::removal(&env.state, Some(id)).await.is_err(), "a phone removed just before its stream opens gets none");
}

async fn code_from(env: &Env, code: &str, headers: &[(&str, &str)], verdict: Option<Verdict>) -> (StatusCode, Value) {
    env.call_from("POST", "/auth/phone", Some(json!({"code": code, "name": "Phone"})), headers, verdict.map(Peer::fixed)).await
}

#[tokio::test]
async fn an_agent_cannot_use_a_code_or_a_phones_key() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let thread = env.new_thread("job").await;
    let code = pair_code(&env).await;
    let agent = || Some(Verdict::Agent { pid: 4242, pane_comm: "claude".into() });
    let unknown = || Some(Verdict::Unknown("no socket".into()));
    for (who, verdict) in [("an agent", agent()), ("an unknown process", unknown()), ("no connection info", None), ("a direct call from another machine", Some(Verdict::Remote))] {
        let (s, _) = code_from(&env, &code, &[PHONE_AT], verdict.clone()).await;
        assert_eq!(s, 403, "a code from {who}");
        let headers = [("cookie", cookie.as_str()), ("host", HOST), ("origin", URL), PHONE_AT];
        for (method, path, body) in [("GET", "/api/me".to_string(), None), ("GET", "/api/stream".into(), None), ("POST", format!("/api/threads/{thread}/pause"), Some(json!({})))] {
            let (s, v) = env.call_from(method, &path, body, &headers, verdict.clone().map(Peer::fixed)).await;
            assert_eq!(s, 403, "a key from {who} on {method} {path}: {v}");
        }
    }
    let (_, v) = code_from(&env, &code, &[], agent()).await;
    assert!(v["error"].as_str().unwrap().contains("agent's process"), "{v}");
    assert!(env.sink.count_of(nier::services::bugs::BugKind::ClientTokenFromAgent) > 0);
    assert_eq!(phone_ids(&env).await.len(), 1);
    assert_eq!(code_from(&env, &code, &[PHONE_AT], Some(Verdict::Root)).await.0, 204, "a refused caller does not spend the code");
}

#[tokio::test]
async fn through_the_proxy_only_another_device_of_the_private_network_is_a_phone() {
    let env = phone_env().await;
    let code = pair_code(&env).await;
    let ours = [("x-forwarded-for", "127.0.0.1")];
    let container = [("x-forwarded-for", "198.51.100.2")];
    let claimed = [("x-forwarded-for", concat!("100.", "64.0.9, 127.0.0.1"))];
    let twice = [PHONE_AT, ("x-forwarded-for", "127.0.0.1")];
    let unreadable = [("x-forwarded-for", "desk")];
    let refused: [&[(&str, &str)]; 6] = [&[], &ours, &container, &claimed, &twice, &unreadable];
    for headers in refused {
        assert_eq!(code_from(&env, &code, headers, Some(Verdict::Root)).await.0, 403, "{headers:?}");
    }
    assert_eq!(code_from(&env, &code, &ours, Some(Verdict::NotAgent)).await.0, 403, "a proxy that runs as this user");
    assert_eq!(code_from(&env, &code, &[PHONE_AT], Some(Verdict::Root)).await.0, 204);

    let cookie = phone_from(&env, &[PHONE_AT]).await;
    let get = async |device: (&str, &str)| env.call_from("GET", "/api/topics", None, &[("cookie", cookie.as_str()), device], Some(Peer::fixed(Verdict::Root))).await.0;
    assert_eq!(get(ours[0]).await, 403);
    assert_eq!(get(PHONE_AT).await, 200);
    let (s, _) = env.call_from("GET", "/api/topics", None, &[("x-nier-client", CLIENT_TOKEN), PHONE_AT], Some(Peer::fixed(Verdict::Root))).await;
    assert_eq!(s, 403, "the computer's key does not come through the proxy");

    let local = common::env_with(|c| c.phone_url = Some("http://127.0.0.1:7342".into())).await;
    let code = pair_code(&local).await;
    assert_eq!(code_from(&local, &code, &[], Some(Verdict::Root)).await.0, 204, "without https there is no proxy to name the device");
}

async fn get_from(env: &Env, cookie: &str, device: Option<&str>) -> (StatusCode, Value) {
    let mut headers = vec![("cookie", cookie)];
    headers.extend(device.map(|d| ("x-forwarded-for", d)));
    env.call_with("GET", "/api/topics", None, &headers).await
}

async fn refusal(env: &Env) -> (Option<i64>, Option<String>) {
    let (s, v) = env.call("GET", "/api/phones", None).await;
    assert_eq!(s, 200);
    (v["phones"][0]["refused_at"].as_i64(), v["phones"][0]["refused_from"].as_str().map(str::to_string))
}

#[tokio::test]
async fn a_key_works_only_from_the_tailscale_addresses_of_its_phone() {
    for paired_at in [concat!("100.", "64.0.9"), concat!("fd7a", ":115c:a1e0::9")] {
        let env = phone_env().await;
        let cookie = phone_from(&env, &[("x-forwarded-for", paired_at)]).await;
        for own in [concat!("100.", "64.0.9"), concat!("fd7a", ":115c:a1e0::9"), concat!("::ffff:100.", "64.0.9")] {
            assert_eq!(get_from(&env, &cookie, Some(own)).await.0, 200, "{own}, paired at {paired_at}");
        }
        assert_eq!(refusal(&env).await, (None, None));

        let before = nier::db::now_ms() - 89 * DAY_MS;
        sqlx::query("UPDATE phones SET last_seen = ?").bind(before).execute(&env.state.pool).await.unwrap();
        for (other, shown) in [(Some(concat!("100.", "64.0.10")), Some(concat!("100.", "64.0.10"))), (Some(concat!("fd7a", ":115c:a1e0::a")), Some(concat!("fd7a", ":115c:a1e0::a"))), (None, None)] {
            let (s, v) = get_from(&env, &cookie, other).await;
            assert_eq!(s, 403, "{other:?}, paired at {paired_at}");
            assert!(v["error"].as_str().unwrap().contains("add it again"), "{v}");
            let (at, from) = refusal(&env).await;
            assert!(at.is_some_and(|at| at > before));
            assert_eq!(from.as_deref(), shown);
        }
        let headers = [("cookie", cookie.as_str()), ("host", HOST), ("origin", URL), ("x-forwarded-for", concat!("100.", "64.0.10"))];
        let (s, _) = env.call_with("POST", "/api/topics", Some(json!({"name": "stolen", "kind": "task"})), &headers).await;
        assert_eq!(s, 403);
        let (s, _, _) = send(&env, "GET", "/api/me", None, &headers).await;
        assert_eq!(s, 403);
        let topics: i64 = sqlx::query_scalar("SELECT count(*) FROM topics WHERE name = 'stolen'").fetch_one(&env.state.pool).await.unwrap();
        let seen: i64 = sqlx::query_scalar("SELECT last_seen FROM phones").fetch_one(&env.state.pool).await.unwrap();
        assert_eq!((topics, seen), (0, before), "another device neither writes nor keeps the key alive");
    }
}

#[tokio::test]
async fn a_key_paired_without_the_proxy_is_refused_through_it() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    assert_eq!(get_from(&env, &cookie, None).await.0, 200);
    assert_eq!(get_from(&env, &cookie, Some(concat!("100.", "64.0.9"))).await.0, 403);
    assert_eq!(refusal(&env).await.1.as_deref(), Some(concat!("100.", "64.0.9")));
}

struct NoTailscale;

#[async_trait::async_trait]
impl Tailnet for NoTailscale {
    async fn own_user(&self) -> Result<Option<i64>, String> {
        Err("no tailscale here".into())
    }

    async fn device(&self, _: std::net::IpAddr) -> Result<Device, String> {
        Err("no tailscale here".into())
    }
}

#[tokio::test]
async fn no_phone_is_paired_when_tailscale_cannot_give_its_addresses() {
    let mut env = phone_env().await;
    env.state.tailnet = std::sync::Arc::new(NoTailscale);
    let code = pair_code(&env).await;
    assert_eq!(connect_from(&env, &code, &[PHONE_AT]).await, (StatusCode::INTERNAL_SERVER_ERROR, None));
    assert!(phone_ids(&env).await.is_empty());
}

#[tokio::test]
async fn only_a_device_of_this_computers_tailscale_user_connects() {
    for device in [concat!("100.", "64.0.66"), concat!("100.", "64.0.67")] {
        let env = phone_env().await;
        let code = pair_code(&env).await;
        let mut messages = env.state.bus.subscribe();
        assert_eq!(connect_from(&env, &code, &[("x-forwarded-for", device)]).await, (StatusCode::FORBIDDEN, None), "{device}");
        assert!(phone_ids(&env).await.is_empty());
        assert!(messages.try_recv().is_err(), "nothing is announced");
    }
}

#[tokio::test]
async fn a_new_phone_is_announced_to_the_window() {
    let env = phone_env().await;
    let mut messages = env.state.bus.subscribe();
    phone_from(&env, &[PHONE_AT]).await;
    assert_eq!(serde_json::to_value(messages.try_recv().unwrap()).unwrap(), json!({"type": "phone", "name": "Phone"}));
}

#[tokio::test]
async fn a_phones_write_needs_an_origin_equal_to_the_host() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let cookie = cookie.as_str();
    let create = |name: &str| Some(json!({"name": name, "kind": "task"}));
    let refused: [&[(&str, &str)]; 6] = [
        &[("cookie", cookie), ("host", HOST), ("origin", "http://desk.example.ts.net")],
        &[("cookie", cookie), ("host", HOST)],
        &[("cookie", cookie), ("host", HOST), ("origin", "https://elsewhere.example.net")],
        &[("cookie", cookie), ("host", HOST), ("origin", "null")],
        &[("cookie", cookie), ("host", HOST), ("origin", "https://desk.example.ts.net:8443")],
        &[("cookie", cookie), ("origin", URL)],
    ];
    for headers in refused {
        let (s, v) = env.call_with("POST", "/api/topics", create("refused"), headers).await;
        assert_eq!(s, 403, "{:?}", &headers[1..]);
        assert_eq!(v["error"], "a phone's write needs an Origin equal to the Host");
        let (s, _) = env.call_with("DELETE", "/api/threads/1/messages/1", None, headers).await;
        assert_eq!(s, 403);
    }
    let (s, _) = env.call_with("POST", "/api/topics", create("from-phone"), &[("cookie", cookie), ("host", HOST), ("origin", URL)]).await;
    assert_eq!(s, 200);
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM topics").fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(names, ["from-phone"]);
    assert_eq!(get_as(&env, cookie).await, 200, "reading needs no Origin");
}

async fn set_cookie_of(env: &Env, path: &str, cookie: &str) -> (u16, Option<String>) {
    let (s, headers, _) = send(env, "GET", path, None, &[("cookie", cookie)]).await;
    (s.as_u16(), headers.get(header::SET_COOKIE).map(|v| v.to_str().unwrap().to_string()))
}

#[tokio::test]
async fn every_get_me_sets_the_same_key_again_for_90_days_and_no_other_route_does() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    for _ in 0..2 {
        let (s, set) = set_cookie_of(&env, "/api/me", &cookie).await;
        assert_eq!(s, 200);
        let set = set.expect("GET /api/me sets the cookie");
        let mut parts = set.split("; ");
        assert!(parts.next() == Some(cookie.as_str()), "the key is the same, so the other copy stays signed in");
        let attributes: Vec<&str> = parts.collect();
        for attribute in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/", "Max-Age=7776000"] {
            assert!(attributes.contains(&attribute), "the cookie lacks {attribute}");
        }
    }
    for path in ["/api/topics", "/api/items", "/api/slots"] {
        assert_eq!(set_cookie_of(&env, path, &cookie).await, (200, None), "{path}");
    }
    let (s, headers, _) = send(&env, "GET", "/api/me", None, &[("x-nier-client", CLIENT_TOKEN), ("cookie", &cookie)]).await;
    assert_eq!((s.as_u16(), headers.contains_key(header::SET_COOKIE)), (200, false), "the computer's key is not a phone");

    let id = phone_ids(&env).await[0];
    let (s, _) = env.call("DELETE", &format!("/api/phones/{id}"), None).await;
    assert_eq!(s, 204);
    assert_eq!(set_cookie_of(&env, "/api/me", &cookie).await, (401, None));
}

#[tokio::test]
async fn a_key_unused_for_90_days_is_refused_and_last_seen_is_written_once_a_minute() {
    let env = phone_env().await;
    let cookie = phone(&env).await;
    let age = async |ms: i64| {
        let at = nier::db::now_ms() - ms;
        sqlx::query("UPDATE phones SET last_seen = ?").bind(at).execute(&env.state.pool).await.unwrap();
        at
    };
    let seen = async || sqlx::query_scalar::<_, i64>("SELECT last_seen FROM phones").fetch_one(&env.state.pool).await.unwrap();

    let recent = age(30_000).await;
    assert_eq!(get_as(&env, &cookie).await, 200);
    assert_eq!(seen().await, recent);
    let older = age(89 * DAY_MS).await;
    assert_eq!(get_as(&env, &cookie).await, 200);
    assert!(seen().await > older);

    age(91 * DAY_MS).await;
    assert_eq!(set_cookie_of(&env, "/api/me", &cookie).await, (401, None));
    assert!(phone_ids(&env).await.is_empty());
}

const PHONE_ROUTES: [(&str, &str); 4] = [("GET", "/api/phones"), ("POST", "/api/phones/pair"), ("DELETE", "/api/phones/1"), ("POST", "/auth/phone")];

async fn answer_to(app: axum::Router, method: &str, path: &str, headers: &[(&str, &str)]) -> (u16, Value) {
    let body = json!({"code": "0".repeat(32), "name": "Phone"}).to_string();
    let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let mut req = req.body(Body::from(body)).unwrap();
    req.extensions_mut().insert(axum::extract::ConnectInfo(Peer::fixed(Verdict::NotAgent)));
    let res = app.oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn with_the_computers_key(app: axum::Router, method: &str, path: &str) -> (u16, Value) {
    answer_to(app, method, path, &[("x-nier-client", CLIENT_TOKEN)]).await
}

#[tokio::test]
async fn with_phone_access_off_a_phone_gets_404_everywhere_on_either_listener() {
    for (url, mirror) in [(None, false), (Some("http://desk.example.ts.net"), false), (Some(URL), true)] {
        let env = common::env_with(|c| {
            c.phone_url = url.map(str::to_string);
            c.mirror = mirror;
            c.gate_secret = Some("gate-secret-0123456789abcdef".into());
        })
        .await;
        let key = "k".repeat(64);
        nier::db::phones::insert(&env.state.pool, "Phone", &auth::hash(&key), "phone", "", nier::db::now_ms()).await.unwrap();
        let cookie = format!("nier_phone={key}");
        for app in [nier::router(env.state.clone()), nier::extra_router(env.state.clone())] {
            let unknown = with_the_computers_key(app.clone(), "GET", "/api/no-such-route").await;
            assert_eq!(unknown, (404, json!({"error": "not found"})));
            for (method, path) in PHONE_ROUTES {
                for headers in [&[][..], &[("cookie", cookie.as_str())], &[("x-nier-gate", "gate-secret-0123456789abcdef")]] {
                    assert_eq!(answer_to(app.clone(), method, path, headers).await, unknown, "{method} {path} {headers:?} {url:?} mirror {mirror}");
                }
            }
            for path in ["/api/phones/pair", "/auth/phone"] {
                assert_eq!(with_the_computers_key(app.clone(), "POST", path).await, unknown, "{path} {url:?} mirror {mirror}");
            }
        }
        assert_eq!(get_as(&env, &cookie).await, 401);
        let phones: i64 = sqlx::query_scalar("SELECT count(*) FROM phones").fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(phones, 1);
    }
}

#[tokio::test]
async fn with_phone_access_off_the_computer_still_lists_and_removes_phones() {
    for extra in [false, true] {
        let env = common::env().await;
        nier::db::phones::insert(&env.state.pool, "Phone", &auth::hash(&"k".repeat(64)), "phone", "", nier::db::now_ms()).await.unwrap();
        let app = if extra { nier::extra_router(env.state.clone()) } else { nier::router(env.state.clone()) };
        let (status, list) = with_the_computers_key(app.clone(), "GET", "/api/phones").await;
        assert_eq!((status, list["on"].as_bool(), list["phones"][0]["name"].as_str()), (200, Some(false), Some("Phone")));
        assert_eq!(with_the_computers_key(app.clone(), "DELETE", "/api/phones/1").await.0, 204);
        assert_eq!(with_the_computers_key(app, "GET", "/api/phones").await, (200, json!({"on": false, "os": std::env::consts::OS, "phones": []})));
    }
}

#[tokio::test]
async fn with_phone_access_on_the_phone_routes_answer_on_both_listeners() {
    for extra in [false, true] {
        let env = phone_env().await;
        nier::db::phones::insert(&env.state.pool, "Phone", &auth::hash(&"k".repeat(64)), "phone", "", nier::db::now_ms()).await.unwrap();
        let app = if extra { nier::extra_router(env.state.clone()) } else { nier::router(env.state.clone()) };
        let mut got = Vec::new();
        for (method, path) in PHONE_ROUTES {
            got.push(with_the_computers_key(app.clone(), method, path).await.0);
        }
        assert_eq!(got, [200, 200, 204, 401], "extra {extra}");
    }
}

#[tokio::test]
async fn the_list_says_that_phone_access_is_on() {
    let env = phone_env().await;
    let (s, v) = env.call("GET", "/api/phones", None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"on": true, "os": std::env::consts::OS, "phones": []})));
}

#[tokio::test]
async fn without_a_usable_nier_phone_url_phone_access_is_off() {
    let env = common::env().await;
    let mut config = (*env.state.config).clone();
    let mut address = |url: &str, mirror: bool| {
        config.phone_url = Some(url.into());
        config.mirror = mirror;
        config.phone_address().map(str::to_string)
    };
    assert_eq!(address("https://desk.example.ts.net/", false).as_deref(), Some(URL));
    assert_eq!(address("http://127.0.0.1:7342", false).as_deref(), Some("http://127.0.0.1:7342"));
    for off in ["http://desk.example.ts.net", "desk.example.ts.net", "https://", "https://desk.example.ts.net/nier", "https://someone@example.com", "ftp://desk.example.ts.net"] {
        assert_eq!(address(off, false), None, "{off}");
    }
    assert_eq!(address(URL, true), None, "a mirror takes no phone");

    let local = common::env_with(|c| c.phone_url = Some("http://127.0.0.1:7342".into())).await;
    let code = pair_code(&local).await;
    let (s, cookie) = connect(&local, &code).await;
    assert_eq!(s, 204);
    assert!(!cookie.unwrap().contains("Secure"));
}

#[tokio::test]
async fn the_mirror_copy_holds_no_phone() {
    let env = phone_env().await;
    phone(&env).await;
    let key_hash: String = sqlx::query_scalar("SELECT key_hash FROM phones").fetch_one(&env.state.pool).await.unwrap();
    let copy = env.dir.path().join("copy.db");
    nier::db::vacuum_into(&env.state.config.db_path, &copy).await.unwrap();
    nier::db::scrub_for_mirror(&copy, nier::services::redact::MARK).await.unwrap();
    let pool = sqlx::SqlitePool::connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&copy).read_only(true)).await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM phones").fetch_one(&pool).await.unwrap();
    pool.close().await;
    assert_eq!(rows, 0);
    let raw = std::fs::read(&copy).unwrap();
    assert!(!raw.windows(key_hash.len()).any(|w| w == key_hash.as_bytes()), "the hash is not left in free pages");
}

async fn over_tcp(addr: &str, method: &str, path: &str, headers: &str, body: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = None;
    for _ in 0..200 {
        if let Ok(s) = tokio::net::TcpStream::connect(addr).await {
            stream = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut stream = stream.expect("the extra address never answered");
    let request = format!("{method} {path} HTTP/1.1\r\nhost: {HOST}\r\nconnection: close\r\ncontent-length: {}\r\n{headers}\r\n{body}", body.len());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn several_extra_addresses_each_serve_the_phone() {
    let env = phone_env().await;
    let (one, two) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    let addrs = [one.local_addr().unwrap().to_string(), two.local_addr().unwrap().to_string()];
    drop((one, two));
    // The requests come from this test's own process, which is an agent's when an agent runs the tests.
    let not_an_agent = axum::middleware::from_fn(|mut req: Request<Body>, next: axum::middleware::Next| async move {
        req.extensions_mut().insert(axum::extract::ConnectInfo(Peer::fixed(Verdict::NotAgent)));
        next.run(req).await
    });
    let listeners = nier::http::extra_listener::spawn(format!("{}, {}", addrs[0], addrs[1]), nier::extra_router(env.state.clone()).layer(not_an_agent));

    let code = pair_code(&env).await;
    let body = json!({"code": code, "name": "Phone"}).to_string();
    let answer = over_tcp(&addrs[0], "POST", "/auth/phone", "content-type: application/json\r\n", &body).await;
    assert!(answer.starts_with("HTTP/1.1 204"));
    let cookie = answer.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().split(';').next().unwrap();
    for addr in &addrs {
        let answer = over_tcp(addr, "GET", "/api/topics", &format!("cookie: {cookie}\r\n"), "").await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{addr}");
    }
    listeners.abort();
}

static LOGS: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Capture;

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        LOGS.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn no_code_and_no_key_reaches_the_logs_the_bug_reports_or_an_error() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_ansi(false).with_writer(|| Capture).try_init().unwrap();
    let env = phone_env().await;
    let code = pair_code(&env).await;
    let (s, headers, _) = send(&env, "POST", "/auth/phone", Some(json!({"code": code, "name": "Phone"})), &[]).await;
    assert_eq!(s, 204);
    let cookie = headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    let key = cookie.split_once('=').unwrap().1.to_string();
    let id = phone_ids(&env).await[0];
    let mut errors = String::new();
    let (_, _, v) = send(&env, "POST", "/auth/phone", Some(json!({"code": code, "name": "Phone"})), &[]).await;
    errors.push_str(&v.to_string());
    assert_eq!(get_as(&env, &cookie).await, 200);
    let (_, v) = env.call_with("POST", "/api/topics", Some(json!({"name": "x", "kind": "task"})), &[("cookie", &cookie)]).await;
    errors.push_str(&v.to_string());
    let (_, v) = env.call_with("POST", "/api/phones/pair", None, &[("x-nier-worker", "w"), ("cookie", &cookie)]).await;
    errors.push_str(&v.to_string());
    env.call("DELETE", &format!("/api/phones/{id}"), None).await;
    let (_, v) = env.call_with("GET", "/api/topics", None, &[("cookie", &cookie)]).await;
    errors.push_str(&v.to_string());

    let logs = String::from_utf8_lossy(&LOGS.lock().unwrap()).into_owned();
    assert!(logs.contains("INSERT INTO phones"), "the capture saw the statements of this flow");
    let reports = format!("{:?}", env.sink.reports.lock().unwrap());
    assert!(!reports.is_empty() && errors.len() > 20);
    for (what, text) in [("logs", &logs), ("bug reports", &reports), ("error bodies", &errors)] {
        assert!(!text.contains(&code), "the code is in the {what}");
        assert!(!text.contains(&key), "the key is in the {what}");
    }
}
