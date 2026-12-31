mod common;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request};
use common::Env;
use http_body_util::BodyExt;
use nier::db::listeners::{self as q, ListenerRow, hook as hq};
use nier::db::now_ms;
use nier::http::hook_port::{HookPort, HookStatus};
use nier::services::listeners::verify::{self, Call, Proof, Refused};
use nier::services::listeners::{WEBHOOK_BODIES_AT_ONCE, WEBHOOK_BODY_BYTES};
use nier::services::stream::StreamMsg;
use ring::hmac;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

const PASTED: &str = "pasted-by-hand-7f3a9c12";
const MINUTE: i64 = 60_000;

async fn env() -> Env {
    let mut env = common::env().await;
    env.state.hook_port = Arc::new(HookPort::new(0));
    env
}

struct Hook {
    id: i64,
    hook_id: String,
    path: String,
    /// The given or pasted secret, or the token of the address.
    secret: String,
}

async fn thread(env: &Env, name: &str) -> (i64, i64) {
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    (v["id"].as_i64().unwrap(), v["threads"][0]["id"].as_i64().unwrap())
}

/// A webhook with the proof and what `patch` adds; a pasted one has its secret unless `proof` is "waiting".
async fn hook_in(env: &Env, thread: i64, proof: &str, patch: Value) -> Hook {
    let stored = if proof == "waiting" { "pasted" } else { proof };
    let mut input = json!({"name": "Site", "source": "webhook", "effect": "prompt", "effect_text": "Look.", "with_text": true, "proof": stored});
    for (key, value) in patch.as_object().unwrap() {
        input[key] = value.clone();
    }
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/listeners"), Some(input)).await;
    assert_eq!(s, 200, "{v}");
    let (id, hook_id) = (v["id"].as_i64().unwrap(), v["hook_id"].as_str().unwrap().to_string());
    let mut hook = Hook { id, path: format!("/hook/{hook_id}"), hook_id, secret: String::new() };
    match proof {
        "given" => hook.secret = shown(env, "GET", id).await.1,
        "address" => {
            hook.secret = shown(env, "GET", id).await.0.rsplit('/').next().unwrap().to_string();
            hook.path = format!("{}/{}", hook.path, hook.secret);
        }
        "pasted" => hook.secret = paste(env, id, PASTED).await,
        _ => {}
    }
    hook
}

async fn hook(env: &Env, thread: i64, proof: &str) -> Hook {
    hook_in(env, thread, proof, json!({})).await
}

async fn shown(env: &Env, method: &str, id: i64) -> (String, String) {
    let (s, v) = env.call(method, &format!("/api/listeners/{id}/secret"), None).await;
    assert_eq!(s, 200, "{v}");
    (v["address"].as_str().unwrap().to_string(), v["secret"].as_str().unwrap_or_default().to_string())
}

async fn paste(env: &Env, id: i64, secret: &str) -> String {
    let (s, v) = env.call("PUT", &format!("/api/listeners/{id}/secret"), Some(json!({"secret": secret}))).await;
    assert_eq!(s, 200, "{v}");
    secret.to_string()
}

async fn row(env: &Env, id: i64) -> ListenerRow {
    q::get(&env.state.pool, id).await.unwrap().unwrap()
}

async fn sql(env: &Env, statement: &str) {
    sqlx::query(sqlx::AssertSqlSafe(statement.to_string())).execute(&env.state.pool).await.unwrap();
}

async fn signals(env: &Env, id: i64) -> Vec<(String, Option<String>)> {
    sqlx::query_as("SELECT summary, body FROM listener_signals WHERE listener_id = ? ORDER BY id").bind(id).fetch_all(&env.state.pool).await.unwrap()
}

async fn count(env: &Env, id: i64) -> usize {
    signals(env, id).await.len()
}

async fn note(env: &Env, id: i64) -> String {
    row(env, id).await.last_call_note.unwrap_or_default()
}

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }

    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
}

fn headers(list: &[(&str, &str)]) -> HeaderMap {
    list.iter().map(|(name, value)| (HeaderName::from_bytes(name.as_bytes()).unwrap(), HeaderValue::from_str(value).unwrap())).collect()
}

/// A call as a site makes it, the note of the call before forgotten so that this one is written.
async fn send(env: &Env, method: &str, path: &str, sent: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Answer {
    sql(env, "UPDATE listeners SET last_call = NULL").await;
    send_now(env, method, path, sent, body).await
}

async fn send_now(env: &Env, method: &str, path: &str, sent: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Answer {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in sent {
        request = request.header(*name, *value);
    }
    let response = env.app().oneshot(request.body(Body::from(body.into())).unwrap()).await.unwrap();
    let (parts, body) = response.into_parts();
    Answer { status: parts.status.as_u16(), headers: parts.headers, body: body.collect().await.unwrap().to_bytes().to_vec() }
}

async fn post(env: &Env, hook: &Hook, sent: &[(&str, &str)], body: &str) -> u16 {
    send(env, "POST", &hook.path, sent, body).await.status
}

fn tag(algorithm: hmac::Algorithm, key: &[u8], text: &str) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(algorithm, key), text.as_bytes()).as_ref().to_vec()
}

fn sha256(key: &str, text: &str) -> String {
    hex::encode(tag(hmac::HMAC_SHA256, key.as_bytes(), text))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
    let mut out: String = bits.as_bytes().chunks(6).map(|c| char::from(LETTERS[usize::from_str_radix(&format!("{:0<6}", std::str::from_utf8(c).unwrap()), 2).unwrap()])).collect();
    while !out.len().is_multiple_of(4) {
        out.push('=');
    }
    out
}

fn check(row: &ListenerRow, secret: &str, sent: &[(&str, &str)], url: &str, body: &str, now: i64) -> Result<Proof, Refused> {
    verify::check(row, secret, &Call { headers: &headers(sent), url, body: body.as_bytes(), now_ms: now })
}

fn by(header: &str) -> Result<Proof, Refused> {
    Ok(Proof::Signature(header.to_string()))
}

async fn pasted_row(env: &Env) -> ListenerRow {
    let (_, t) = thread(env, "vectors").await;
    let hook = hook(env, t, "pasted").await;
    row(env, hook.id).await
}

struct Published {
    scheme: &'static str,
    secret: &'static str,
    headers: Vec<(&'static str, &'static str)>,
    url: &'static str,
    body: &'static str,
    /// The time the example is signed at, in milliseconds; none for a scheme without a time.
    at: Option<(i64, &'static str)>,
}

const SLACK_BODY: &str = "token=xyzz0WbapA4vBCDEFasx0q6G&team_id=T1DC2JH3J&team_domain=testteamnow&channel_id=G8PSS9T3V&channel_name=foobar&user_id=U2CERLKJA&user_name=roadrunner&command=%2Fwebhook-collect&text=&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2FT1DC2JH3J%2F397700885554%2F96rGlfmibIGlgcZRskXaIFfN&trigger_id=398738663015.47445629121.803a0bc887a14d10d2c447fce8b6703c";
const HUBSPOT_BODY: &str = r#"[{"eventId":531833541,"subscriptionId":3923621,"portalId":48807704,"appId":16111050,"occurredAt":1752613920733,"subscriptionType":"contact.creation","attemptNumber":0,"objectId":138017612137,"changeFlag":"CREATED","changeSource":"CRM_UI","sourceId":"userId:76023669"}]"#;

/// The examples of the sites' own documentation, as they are.
fn published() -> Vec<Published> {
    let one = |scheme, secret, headers, body| Published { scheme, secret, headers, url: "", body, at: None };
    vec![
        // docs.github.com, "Validating webhook deliveries".
        one("X-Hub-Signature-256", "It's a Secret to Everybody", vec![("X-Hub-Signature-256", "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17")], "Hello, World!"),
        // docs.slack.dev, "Verifying requests from Slack".
        Published { at: Some((1_531_420_618_000, "X-Slack-Request-Timestamp")), ..one("X-Slack-Signature", "8f742231b10e8888abcd99yyyzzz85a5", vec![("X-Slack-Signature", "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b503"), ("X-Slack-Request-Timestamp", "1531420618")], SLACK_BODY) },
        // docs.svix.com, "Verifying webhooks manually", under Svix's names and under the standard's.
        Published { at: Some((1_731_705_121_000, "svix-timestamp")), ..one("svix-signature", "whsec_plJ3nmyCDGBKInavdOK15jsl", vec![("svix-id", "msg_loFOjxBNrRLzqYUf"), ("svix-timestamp", "1731705121"), ("svix-signature", "v1,rAvfW3dJ/X/qxhsaXPOyyCGmRKsaKWcsNccKXlIktD0=")], r#"{"event_type":"ping","data":{"success":true}}"#) },
        Published { at: Some((1_614_265_330_000, "webhook-timestamp")), ..one("webhook-signature", "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw", vec![("webhook-id", "msg_p5jXN8AQM9LWM0D4loKWxJek"), ("webhook-timestamp", "1614265330"), ("webhook-signature", "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=")], r#"{"test": 2432232314}"#) },
        // developer.squareup.com, "Validate webhook events".
        Published { url: "https://example.com/webhook", ..one("x-square-hmacsha256-signature", "asdf1234", vec![("x-square-hmacsha256-signature", "2kRE5qRU2tR+tBGlDwMEw2avJ7QM4ikPYD/PJ3bd9Og=")], r#"{"hello":"world"}"#) },
        // developers.hubspot.com, "Validating requests", the v3 Java example.
        Published { url: "https://webhook.site/335453f5-94b3-49d9-b684-a55354d4b8df", at: Some((1_752_613_922_216, "X-HubSpot-Request-Timestamp")), ..one("X-HubSpot-Signature-v3", "cfc68c0b-4b4e-4ef8-b764-95350e4ea479", vec![("X-HubSpot-Signature-v3", "gbj1XPRvUt0noT7i7fXfTzOD4sLzQmf0VT28ZYq0EYg="), ("X-HubSpot-Request-Timestamp", "1752613922216")], HUBSPOT_BODY) },
        // developers.notion.com, "Webhooks": the verification body, signed by openssl with a made-up token since GitHub refuses the sample one.
        one("X-Notion-Signature", "example-verification-token", vec![("X-Notion-Signature", "sha256=235e056a88dd3adf80741a78486f32bacb2f5bfa264a30ad0bc2578af0801a0c")], r#"{"verification_token":"example-verification-token"}"#),
    ]
}

#[tokio::test]
async fn the_published_examples_are_accepted_and_nothing_near_them() {
    let env = env().await;
    let row = pasted_row(&env).await;
    for example in published() {
        let scheme = example.scheme;
        let now = example.at.map_or(0, |(at, _)| at);
        let body = example.body;
        assert_eq!(check(&row, example.secret, &example.headers, example.url, body, now), by(scheme), "{scheme}");
        let altered = format!("{}{}", &body[..body.len() - 1], "?");
        assert_eq!(check(&row, example.secret, &example.headers, example.url, &altered, now), Err(Refused::Signature), "{scheme}: one byte");
        let other = if example.secret.starts_with("whsec_") { "whsec_c2VjcmV0c2VjcmV0c2VjcmV0" } else { "another secret" };
        assert_eq!(check(&row, other, &example.headers, example.url, body, now), Err(Refused::Signature), "{scheme}: another secret");
        if !example.url.is_empty() {
            assert_eq!(check(&row, example.secret, &example.headers, "https://elsewhere.example/webhook", body, now), Err(Refused::Signature), "{scheme}: another address");
        }
        let Some((at, time_header)) = example.at else { continue };
        for late in [at + 4 * MINUTE, at - 4 * MINUTE] {
            assert_eq!(check(&row, example.secret, &example.headers, example.url, body, late), by(scheme), "{scheme}");
        }
        assert_eq!(check(&row, example.secret, &example.headers, example.url, body, at + 6 * MINUTE), Err(Refused::Old), "{scheme}");
        assert_eq!(check(&row, example.secret, &example.headers, example.url, body, at - 6 * MINUTE), Err(Refused::Ahead), "{scheme}");
        let without: Vec<_> = example.headers.iter().copied().filter(|(name, _)| *name != time_header).collect();
        assert_eq!(check(&row, example.secret, &without, example.url, body, now), Err(Refused::Missing(time_header.to_string())), "{scheme}");
    }
}

const NOW: i64 = 1_800_000_000_000;
const URL: &str = "https://hooks.example.com/nier/hook/0123456789abcdef";
const BODY: &str = r#"{"action":"created"}"#;
const KEY: &str = "a-shared-secret";

/// The headers a site sends at `at`, signed as its documentation says, over `body` with `secret`.
fn as_documented(header: &str, secret: &str, body: &str, at: i64) -> Vec<(&'static str, String)> {
    let secs = (at / 1000).to_string();
    let rfc = OffsetDateTime::from_unix_timestamp(at / 1000).unwrap().format(&Rfc3339).unwrap();
    let hexed = |text: String| sha256(secret, &text);
    let b64 = |algorithm, text: String| base64(&tag(algorithm, secret.as_bytes(), &text));
    let plain = |name: &'static str| vec![(name, b64(hmac::HMAC_SHA256, body.to_string()))];
    match header {
        "svix-signature" => vec![("svix-id", "msg_1".into()), ("svix-signature", format!("v1,{}", b64(hmac::HMAC_SHA256, format!("msg_1.{secs}.{body}")))), ("svix-timestamp", secs)],
        "webhook-signature" => vec![("webhook-id", "msg_1".into()), ("webhook-signature", format!("v1,{}", b64(hmac::HMAC_SHA256, format!("msg_1.{secs}.{body}")))), ("webhook-timestamp", secs)],
        "Stripe-Signature" => vec![("Stripe-Signature", format!("t={secs},v1={},v0=00", hexed(format!("{secs}.{body}"))))],
        "X-Slack-Signature" => vec![("X-Slack-Signature", format!("v0={}", hexed(format!("v0:{secs}:{body}")))), ("X-Slack-Request-Timestamp", secs)],
        "x-zm-signature" => vec![("x-zm-signature", format!("v0={}", hexed(format!("v0:{secs}:{body}")))), ("x-zm-request-timestamp", secs)],
        "X-Hub-Signature-256" => vec![("X-Hub-Signature-256", format!("sha256={}", hexed(body.into())))],
        "X-Shopify-Hmac-Sha256" => plain("X-Shopify-Hmac-Sha256"),
        "Shopify-Hmac-Sha256" => plain("Shopify-Hmac-Sha256"),
        "X-Dropbox-Signature" => vec![("X-Dropbox-Signature", hexed(body.into()))],
        "X-Notion-Signature" => vec![("X-Notion-Signature", format!("sha256={}", hexed(body.into())))],
        "X-Hook-Signature" => vec![("X-Hook-Signature", hexed(body.into()))],
        "Twitch-Eventsub-Message-Signature" => vec![("Twitch-Eventsub-Message-Id", "m-1".into()), ("Twitch-Eventsub-Message-Signature", format!("sha256={}", hexed(format!("m-1{rfc}{body}")))), ("Twitch-Eventsub-Message-Timestamp", rfc)],
        "x-square-hmacsha256-signature" => vec![("x-square-hmacsha256-signature", b64(hmac::HMAC_SHA256, format!("{URL}{body}")))],
        "X-HubSpot-Signature-v3" => vec![("X-HubSpot-Signature-v3", b64(hmac::HMAC_SHA256, format!("POST{URL}{body}{at}"))), ("X-HubSpot-Request-Timestamp", at.to_string())],
        "X-Trello-Webhook" => vec![("X-Trello-Webhook", b64(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, format!("{body}{URL}")))],
        other => panic!("no documented form for {other}"),
    }
}

fn borrowed<'a>(sent: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    sent.iter().map(|(n, v)| (*n, v.as_str())).collect()
}

#[tokio::test]
async fn each_line_of_the_table_is_checked_as_the_site_documents_it() {
    let env = env().await;
    let row = pasted_row(&env).await;
    let timed = ["webhook-signature", "svix-signature", "Stripe-Signature", "X-Slack-Signature", "x-zm-signature", "Twitch-Eventsub-Message-Signature", "X-HubSpot-Signature-v3"];
    let mut seen = 0;
    for scheme in verify::SCHEMES.iter().filter(|s| s.header != "X-Signature-Ed25519") {
        let header = scheme.header;
        seen += 1;
        let (secret, signing) = if scheme.key == verify::Key::Base64AfterWhsec { (format!("whsec_{}", base64(KEY.as_bytes())), KEY) } else { (KEY.to_string(), KEY) };
        let good = as_documented(header, signing, BODY, NOW);
        assert_eq!(check(&row, &secret, &borrowed(&good), URL, BODY, NOW), by(header), "{header}");
        assert_eq!(check(&row, &secret, &borrowed(&good), URL, &BODY.replace("created", "creates"), NOW), Err(Refused::Signature), "{header}: one byte");
        let forged = as_documented(header, "not-the-secret", BODY, NOW);
        assert_eq!(check(&row, &secret, &borrowed(&forged), URL, BODY, NOW), Err(Refused::Signature), "{header}: another secret");
        if !timed.contains(&header) {
            continue;
        }
        for (at, why) in [(NOW - 6 * MINUTE, Refused::Old), (NOW + 6 * MINUTE, Refused::Ahead)] {
            let late = as_documented(header, signing, BODY, at);
            assert_eq!(check(&row, &secret, &borrowed(&late), URL, BODY, NOW), Err(why), "{header}");
        }
        let without: Vec<_> = good.iter().map(|(n, v)| if header == "Stripe-Signature" { (*n, v.replace("t=", "u=")) } else { (*n, v.clone()) }).filter(|(n, _)| !n.to_ascii_lowercase().ends_with("timestamp")).collect();
        assert!(matches!(check(&row, &secret, &borrowed(&without), URL, BODY, NOW), Err(Refused::Missing(_))), "{header}: no time");
    }
    assert_eq!((seen, verify::SCHEMES.len()), (15, 16), "a new line of the table needs its documented form here");

    let secs = (NOW / 1000).to_string();
    let v0_alone = format!("t={secs},v0={}", sha256(KEY, &format!("{secs}.{BODY}")));
    assert_eq!(check(&row, KEY, &[("Stripe-Signature", &v0_alone)], URL, BODY, NOW), Err(Refused::Signature));
    let unmarked = base64(&tag(hmac::HMAC_SHA256, KEY.as_bytes(), &format!("msg_1.{secs}.{BODY}")));
    let secret = format!("whsec_{}", base64(KEY.as_bytes()));
    let sent = [("webhook-id", "msg_1"), ("webhook-timestamp", secs.as_str()), ("webhook-signature", &format!("v2,{unmarked}"))];
    assert_eq!(check(&row, &secret, &sent, URL, BODY, NOW), Err(Refused::Signature), "only v1");
}

#[tokio::test]
async fn an_ed25519_signature_is_checked_with_the_public_key() {
    let env = env().await;
    let row = pasted_row(&env).await;
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let public = hex::encode(pair.public_key().as_ref());
    let other = hex::encode(Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap().public_key().as_ref());
    let secs = (NOW / 1000).to_string();
    let signature = hex::encode(pair.sign(format!("{secs}{BODY}").as_bytes()).as_ref());
    let sent = [("X-Signature-Ed25519", signature.as_str()), ("X-Signature-Timestamp", secs.as_str())];
    assert_eq!(check(&row, &public, &sent, URL, BODY, NOW), by("X-Signature-Ed25519"));
    assert_eq!(check(&row, &public, &sent, URL, "{}", NOW), Err(Refused::Signature));
    assert_eq!(check(&row, &other, &sent, URL, BODY, NOW), Err(Refused::Signature));
    assert_eq!(check(&row, "not a key", &sent, URL, BODY, NOW), Err(Refused::Key));
    assert_eq!(check(&row, &public, &sent, URL, BODY, NOW + 6 * MINUTE), Err(Refused::Old));
    assert_eq!(check(&row, &public, &sent, URL, BODY, NOW - 6 * MINUTE), Err(Refused::Ahead));
    assert_eq!(check(&row, &public, &sent[..1], URL, BODY, NOW), Err(Refused::Missing("X-Signature-Timestamp".into())));
}

#[tokio::test]
async fn a_check_set_by_hand_reads_its_header_alone_in_hex_or_base64() {
    let env = env().await;
    let (_, t) = thread(&env, "hand").await;
    let secs = (NOW / 1000).to_string();
    let text = format!("{secs}.{BODY}");
    let pair = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
    let public = hex::encode(pair.public_key().as_ref());
    let cases = [
        ("sha256", KEY, tag(hmac::HMAC_SHA256, KEY.as_bytes(), &text)),
        ("sha1", KEY, tag(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, KEY.as_bytes(), &text)),
        ("sha512", KEY, tag(hmac::HMAC_SHA512, KEY.as_bytes(), &text)),
        ("ed25519", public.as_str(), pair.sign(text.as_bytes()).as_ref().to_vec()),
    ];
    for (kind, secret, signed) in cases {
        let by_hand = json!({"check": {"header": "X-Acme-Signature", "kind": kind, "text": "{time:X-Acme-Time}.{body}"}});
        let hook = hook_in(&env, t, "pasted", by_hand).await;
        let row = row(&env, hook.id).await;
        let wrong = hex::encode(vec![0u8; signed.len()]);
        for value in [hex::encode(&signed), base64(&signed), base64(&signed).trim_end_matches('=').to_string(), format!("{wrong} {}", hex::encode(&signed)), format!("v9={wrong},v9={}", base64(&signed))] {
            let sent = [("x-acme-signature", value.as_str()), ("x-acme-time", secs.as_str())];
            assert_eq!(check(&row, secret, &sent, URL, BODY, NOW), by("X-Acme-Signature"), "{kind}: {value}");
        }
        for value in [wrong.clone(), hex::encode(&signed[1..]), format!("{}!", base64(&signed)), base64(&signed).replacen(char::is_alphanumeric, "-", 1)] {
            let sent = [("x-acme-signature", value.as_str()), ("x-acme-time", secs.as_str())];
            assert_eq!(check(&row, secret, &sent, URL, BODY, NOW), Err(Refused::Signature), "{kind}: {value}");
        }
        let github = format!("sha256={}", sha256(secret, BODY));
        assert!(matches!(check(&row, secret, &[("X-Hub-Signature-256", &github)], URL, BODY, NOW), Err(Refused::NoProof(_))), "{kind}: only the named header counts");
    }
    let plain = hook_in(&env, t, "pasted", json!({"check": {"header": "X-Token", "kind": "plain"}})).await;
    let plain = row(&env, plain.id).await;
    assert_eq!(check(&plain, KEY, &[("x-token", KEY)], URL, BODY, NOW), Ok(Proof::Secret));
    for wrong in ["", "a-shared-secre", "a-shared-secrets", "Bearer a-shared-secret"] {
        assert_eq!(check(&plain, KEY, &[("x-token", wrong)], URL, BODY, NOW), Err(Refused::Secret), "{wrong}");
    }
    assert!(matches!(check(&plain, KEY, &[("x-other", KEY)], URL, BODY, NOW), Err(Refused::NoProof(_))));
}

#[tokio::test]
async fn the_given_secret_is_taken_from_any_header_and_nothing_near_it() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    let secret = hook.secret.clone();
    assert_eq!(secret.len(), 64);
    let bearer = format!("Bearer {secret}");
    for (name, value) in [("X-Gitlab-Token", &secret), ("Authorization", &secret), ("Authorization", &bearer), ("X-Whatever-The-Site-Lets-One-Choose", &secret)] {
        let before = count(&env, hook.id).await;
        assert_eq!(post(&env, &hook, &[(name, value)], BODY).await, 200, "{name}: {value}");
        assert_eq!(count(&env, hook.id).await, before + 1, "{name}");
    }
    assert!(row(&env, hook.id).await.proof_seen.is_none(), "a secret sent as it is fixes nothing");
    let kept = count(&env, hook.id).await;
    let other = hex::encode([3u8; 32]);
    for value in [other.as_str(), "", &secret[1..], &secret[..63], &format!("{secret}0"), &format!("Basic {secret}"), &format!("bearer  {secret}")] {
        assert_eq!(post(&env, &hook, &[("X-Gitlab-Token", value)], BODY).await, 401, "{value}");
    }
    assert_eq!(note(&env, hook.id).await, "Refused: no proof. Headers received: x-gitlab-token");
    assert_eq!(post(&env, &hook, &[], BODY).await, 401);
    assert_eq!(note(&env, hook.id).await, "Refused: no proof. No header could hold one");
    let forged = format!("sha256={}", sha256("not-it", BODY));
    assert_eq!(post(&env, &hook, &[("X-Hub-Signature-256", &forged), ("X-Gitlab-Token", &secret)], BODY).await, 401);
    assert_eq!(note(&env, hook.id).await, "Refused: the signature is wrong");
    assert_eq!(count(&env, hook.id).await, kept);
}

#[tokio::test]
async fn a_recorded_call_cannot_be_passed_off_as_a_weaker_proof() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    for proof in ["given", "pasted"] {
        let hook = hook(&env, t, proof).await;
        let mut secret = hook.secret.clone();
        let secs = (now_ms() / 1000).to_string();
        let signed_text = format!("v0:{secs}:{BODY}");
        let slack = format!("v0={}", sha256(&secret, &signed_text));
        assert_eq!(post(&env, &hook, &[("X-Slack-Signature", &slack), ("X-Slack-Request-Timestamp", &secs)], BODY).await, 200);
        assert_eq!(row(&env, hook.id).await.proof_seen.as_deref(), Some("X-Slack-Signature"));
        // The same signature and signed text under a scheme that has no time.
        assert_eq!(post(&env, &hook, &[("X-Hub-Signature-256", &slack)], &signed_text).await, 401, "{proof}");
        let github = format!("sha256={}", sha256(&secret, BODY));
        assert_eq!(post(&env, &hook, &[("X-Hub-Signature-256", &github)], BODY).await, 401, "{proof}: another recognised header");
        assert_eq!(post(&env, &hook, &[("X-Gitlab-Token", &secret)], BODY).await, 401, "{proof}: the secret as it is");
        assert_eq!(count(&env, hook.id).await, 1);

        if proof == "given" {
            secret = shown(&env, "POST", hook.id).await.1;
            assert_eq!(post(&env, &hook, &[("X-Hub-Signature-256", &github)], BODY).await, 401, "the old secret stops at once");
        } else {
            secret = paste(&env, hook.id, "the-next-pasted-secret").await;
        }
        assert!(row(&env, hook.id).await.proof_seen.is_none());
        let github = format!("sha256={}", sha256(&secret, BODY));
        assert_eq!(post(&env, &hook, &[("X-Hub-Signature-256", &github)], BODY).await, 200, "{proof}: any recognised header again");
        assert_eq!(row(&env, hook.id).await.proof_seen.as_deref(), Some("X-Hub-Signature-256"));
    }
}

#[tokio::test]
async fn each_proof_takes_its_own_address_and_secret_alone() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let given = hook(&env, t, "given").await;
    let address = hook(&env, t, "address").await;
    let pasted = hook(&env, t, "waiting").await;
    let right = [("X-Gitlab-Token", given.secret.as_str())];
    assert_eq!(send(&env, "POST", &format!("{}/{}", given.path, address.secret), &right, BODY).await.status, 404);
    assert_eq!(send(&env, "POST", &format!("/hook/{}", address.hook_id), &[("X-Gitlab-Token", &address.secret)], BODY).await.status, 404);
    assert_eq!(post(&env, &address, &[], BODY).await, 200, "the address is the proof");
    assert_eq!(row(&env, address.id).await.proof_seen.as_deref(), Some("address"));
    assert_eq!(note(&env, address.id).await, "Signal received");
    assert_eq!(post(&env, &address, &[("X-Hub-Signature-256", "sha256=00")], BODY).await, 200);
    assert_eq!(note(&env, address.id).await, "Signal received. This site signs its calls: it can be checked");

    let github = format!("sha256={}", sha256(PASTED, BODY));
    assert_eq!(post(&env, &pasted, &[("X-Hub-Signature-256", &github)], BODY).await, 401);
    assert_eq!(note(&env, pasted.id).await, "Refused: no secret pasted yet");
    let (s, v) = env.call("GET", &format!("/api/listeners/{}/signals", pasted.id), None).await;
    assert_eq!((s.as_u16(), v["signals"].as_array().unwrap().len()), (200, 0));
    paste(&env, pasted.id, PASTED).await;
    assert_eq!(post(&env, &pasted, &[("X-Gitlab-Token", PASTED)], BODY).await, 401, "the pasted secret sent as it is");
    assert_eq!(post(&env, &pasted, &[("Authorization", &format!("Bearer {PASTED}"))], BODY).await, 401);
    assert_eq!(post(&env, &pasted, &[("X-Hub-Signature-256", &github)], BODY).await, 200);
    assert_eq!(count(&env, pasted.id).await, 1);
}

#[tokio::test]
async fn an_unknown_or_wrong_address_looks_like_any_other() {
    let env = env().await;
    let (topic, t) = thread(&env, "shop").await;
    let given = hook(&env, t, "given").await;
    let address = hook(&env, t, "address").await;
    let off = hook(&env, t, "given").await;
    let right = [("X-Gitlab-Token", given.secret.as_str())];
    assert_eq!(env.call("POST", &format!("/api/listeners/{}/state", off.id), Some(json!({"to": "off"}))).await.0, 200);
    let (gone, t2) = thread(&env, "gone").await;
    let archived = hook(&env, t2, "given").await;
    assert_eq!(env.call("POST", &format!("/api/topics/{gone}/archive"), None).await.0, 200);

    let unknown = send(&env, "POST", "/hook/0000000000000000", &right, BODY).await;
    assert_eq!((unknown.status, unknown.text()), (404, r#"{"error":"not found"}"#));
    let wrong_token = format!("/hook/{}/{}", address.hook_id, "0".repeat(32));
    let part_token = address.path[..address.path.len() - 1].to_string();
    let cases = [
        ("POST", wrong_token.clone(), vec![]),
        ("GET", format!("{wrong_token}?challenge=abc"), vec![]),
        ("POST", part_token, vec![]),
        ("POST", "/hook/%FF".to_string(), vec![]),
        ("POST", off.path.clone(), vec![("X-Gitlab-Token", off.secret.as_str())]),
        ("GET", format!("{}?challenge=abc", off.path), vec![]),
        ("POST", archived.path.clone(), vec![("X-Gitlab-Token", archived.secret.as_str())]),
        ("GET", "/hook/0000000000000000?challenge=abc".to_string(), vec![]),
    ];
    for (method, path, sent) in cases {
        let answer = send_now(&env, method, &path, &sent, BODY).await;
        assert_eq!((answer.status, &answer.headers, &answer.body), (unknown.status, &unknown.headers, &unknown.body), "{method} {path}");
    }
    assert_eq!(count(&env, off.id).await + count(&env, archived.id).await + count(&env, address.id).await, 0);
    for id in [off.id, archived.id, address.id] {
        assert!(row(&env, id).await.last_call.is_none(), "nothing is written for them");
    }

    assert_eq!(env.call("POST", &format!("/api/threads/{t}/pause"), None).await.0, 200);
    assert_eq!(post(&env, &given, &right, BODY).await, 200, "a paused conversation keeps its signals");
    sql(&env, &format!("UPDATE topics SET state = 'paused' WHERE id = {topic}")).await;
    assert_eq!(post(&env, &given, &right, BODY).await, 200, "a paused topic too");
    sql(&env, &format!("UPDATE threads SET state = 'done' WHERE topic_id = {topic}")).await;
    assert_eq!(post(&env, &given, &right, BODY).await, 404, "no open conversation");
    assert_eq!(count(&env, given.id).await, 2);
}

#[tokio::test]
async fn a_body_over_the_bound_and_a_ninth_body_are_turned_away() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    let right = [("X-Gitlab-Token", hook.secret.as_str())];
    let most = vec![b'x'; WEBHOOK_BODY_BYTES];
    assert_eq!(send(&env, "POST", &hook.path, &right, most.clone()).await.status, 200);
    let over = [most, vec![b'x']].concat();
    assert_eq!(send(&env, "POST", &hook.path, &right, over.clone()).await.status, 413);
    assert_eq!(note(&env, hook.id).await, "Refused: the body is over 5 MB");
    assert_eq!(send(&env, "POST", "/hook/0000000000000000", &right, over).await.status, 404, "the address is looked up first");
    assert_eq!(count(&env, hook.id).await, 1);

    let places = &env.state.listeners.receive.bodies;
    assert_eq!(places.available_permits(), WEBHOOK_BODIES_AT_ONCE);
    let taken = places.acquire_many(8).await.unwrap();
    let started = std::time::Instant::now();
    assert_eq!(send(&env, "POST", &hook.path, &right, BODY).await.status, 503);
    assert!(started.elapsed() >= Duration::from_secs(10), "{:?}", started.elapsed());
    assert_eq!(note(&env, hook.id).await, "Refused: too many calls at once");
    drop(taken);
    assert_eq!(send(&env, "POST", &hook.path, &right, BODY).await.status, 200);
    assert_eq!(places.available_permits(), WEBHOOK_BODIES_AT_ONCE);
}

#[tokio::test]
async fn a_condition_and_a_repeated_delivery_give_no_signal() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let hook = hook_in(&env, t, "given", json!({"field": "object.status", "field_values": ["failed", "3", "true"]})).await;
    let right = [("X-Gitlab-Token", hook.secret.as_str())];
    for (body, said) in [
        (r#"{"object":{}}"#, "No signal: object.status is absent"),
        (r#"{"object":{"status":null}}"#, "No signal: object.status is absent"),
        (r#"{"object":{"status":"passed-SECRETWORD"}}"#, "No signal: object.status is not one of the values"),
    ] {
        assert_eq!(post(&env, &hook, &right, body).await, 200, "{body}");
        assert_eq!(note(&env, hook.id).await, said);
    }
    assert_eq!(count(&env, hook.id).await, 0);
    for body in [r#"{"object":{"status":"failed"}}"#, r#"{"object":{"status":3}}"#, r#"{"object":{"status":true}}"#] {
        assert_eq!(post(&env, &hook, &right, body).await, 200);
    }
    let summaries: Vec<String> = signals(&env, hook.id).await.into_iter().map(|(s, _)| s).collect();
    assert_eq!(summaries, ["object.status = failed", "object.status = 3", "object.status = true"]);

    let failed = r#"{"object":{"status":"failed"}}"#;
    let token = ("X-Gitlab-Token", hook.secret.as_str());
    for (n, name) in ["webhook-id", "Idempotency-Key", "X-GitHub-Delivery", "svix-id", "X-Shopify-Webhook-Id", "Shopify-Webhook-Id", "Twitch-Eventsub-Message-Id"].into_iter().enumerate() {
        let id = format!("delivery-{n}");
        let before = count(&env, hook.id).await;
        assert_eq!(post(&env, &hook, &[("X-Gitlab-Token", "wrong"), (name, &id)], failed).await, 401);
        assert_eq!(post(&env, &hook, &[token, (name, &id)], failed).await, 200);
        assert_eq!(count(&env, hook.id).await, before + 1, "{name}: a refused call leaves no trace of the id");
        assert_eq!(post(&env, &hook, &[token, (name, &id)], failed).await, 200);
        assert_eq!(count(&env, hook.id).await, before + 1, "{name}");
        assert_eq!(note(&env, hook.id).await, "No signal: this delivery was received already");
    }
    let before = count(&env, hook.id).await;
    for _ in 0..2 {
        assert_eq!(post(&env, &hook, &[token], failed).await, 200);
    }
    assert_eq!(count(&env, hook.id).await, before + 2);

    // The note is written once a second at most.
    assert_eq!(post(&env, &hook, &[token], failed).await, 200);
    let said = note(&env, hook.id).await;
    assert_eq!(send_now(&env, "POST", &hook.path, &[], failed).await.status, 401);
    assert_eq!(note(&env, hook.id).await, said);
}

#[tokio::test]
async fn every_kind_of_body_is_a_signal() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let plain = hook(&env, t, "given").await;
    let conditional = hook_in(&env, t, "given", json!({"field": "payload.action", "field_values": ["opened"]})).await;
    let form = "application/x-www-form-urlencoded";
    let cases: Vec<(&str, Vec<u8>, &str, &str)> = vec![
        ("application/json", BODY.into(), "JSON, 20 bytes", "No signal: payload.action is absent"),
        ("text/whatever", r#"[{"a":1}]"#.into(), "JSON, 9 bytes", "No signal: payload.action is absent"),
        (form, "a=1&b=2".into(), "form, 7 bytes", "No signal: payload.action is absent"),
        (form, "payload=%7B%22action%22%3A%22opened%22%7D".into(), "form, 41 bytes", "Signal received"),
        ("text/plain", "it is done".into(), "text, 10 bytes", "No signal: this body (text) has no fields to look at"),
        ("text/xml", "<done/>".into(), "XML, 7 bytes", "No signal: this body (XML) has no fields to look at"),
        ("multipart/form-data; boundary=x", "--x--".into(), "multipart, 5 bytes", "No signal: this body (multipart) has no fields to look at"),
        ("application/octet-stream", vec![0xff; 12 * 1024], "binary, 12 KB", "No signal: this body (binary) has no fields to look at"),
        ("application/json", Vec::new(), "empty", "No signal: this body (empty) has no fields to look at"),
    ];
    for (kind, body, summary, said) in cases {
        let sent = |hook: &Hook| [("content-type", kind.to_string()), ("X-Gitlab-Token", hook.secret.clone())];
        assert_eq!(send(&env, "POST", &plain.path, &borrowed(&sent(&plain)), body.clone()).await.status, 200, "{kind}");
        let (shown, text) = signals(&env, plain.id).await.pop().unwrap();
        assert_eq!(shown, summary, "{kind}");
        let readable = if summary.starts_with("binary") || summary == "empty" { summary.to_string() } else { String::from_utf8(body.clone()).unwrap() };
        assert_eq!(text.as_deref(), Some(readable.as_str()), "{kind}");
        assert_eq!(send(&env, "POST", &conditional.path, &borrowed(&sent(&conditional)), body).await.status, 200);
        assert_eq!(note(&env, conditional.id).await, said, "{kind}");
    }
    assert_eq!((count(&env, plain.id).await, count(&env, conditional.id).await), (9, 1));
    let by_name = hook_in(&env, t, "given", json!({"field": "object.kind", "field_values": ["x"]})).await;
    assert_eq!(send(&env, "POST", &by_name.path, &[("content-type", form), ("X-Gitlab-Token", &by_name.secret)], "object.kind=x").await.status, 200);
    assert_eq!(signals(&env, by_name.id).await[0].0, "object.kind = x");
}

async fn contact(env: &Env, hook: &Hook, method: &str, query: &str, sent: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let before = count(env, hook.id).await;
    let answer = send(env, method, &format!("{}{query}", hook.path), sent, body).await;
    assert_eq!(count(env, hook.id).await, before, "{method} {query} {body}: not a signal");
    let kind = answer.header("content-type").to_string();
    if !kind.is_empty() && answer.status == 200 {
        assert_eq!(answer.header("x-content-type-options"), "nosniff");
    }
    (answer.status, kind, answer.text().to_string())
}

fn text(body: &str) -> (u16, String, String) {
    (200, "text/plain; charset=utf-8".into(), body.into())
}

fn as_json(body: &str) -> (u16, String, String) {
    (200, "application/json".into(), body.into())
}

fn nothing(status: u16) -> (u16, String, String) {
    (status, String::new(), String::new())
}

#[tokio::test]
async fn a_site_testing_the_address_is_answered_without_a_signal() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let given = hook(&env, t, "given").await;
    let address = hook(&env, t, "address").await;
    for hook in [&given, &address] {
        assert_eq!(contact(&env, hook, "POST", "?validationToken=Validation%3A+abc", &[], "").await, text("Validation: abc"));
        assert_eq!(contact(&env, hook, "GET", "?hub.mode=subscribe&hub.topic=https%3A%2F%2Fa.example&hub.challenge=xyz-1", &[], "").await, text("xyz-1"));
        assert_eq!(contact(&env, hook, "GET", "?hub.mode=subscribe&hub.challenge=1158201444&hub.verify_token=anything", &[], "").await, text("1158201444"));
        assert_eq!(contact(&env, hook, "GET", "?hub.mode=subscribe&hub.challenge=15f7d1a91c1f40f8a748fd134752feb3", &[], "").await, as_json(r#"{"hub.challenge":"15f7d1a91c1f40f8a748fd134752feb3"}"#));
        assert_eq!(contact(&env, hook, "GET", "?challenge=%3Cscript%3Ealert(1)%3C%2Fscript%3E", &[], "").await, text("<script>alert(1)</script>"));
        assert_eq!(contact(&env, hook, "GET", "", &[("x-okta-verification-challenge", "ok-1")], "").await, as_json(r#"{"verification":"ok-1"}"#));
        sql(&env, "UPDATE listeners SET last_call = NULL").await;
        let options = send(&env, "OPTIONS", &hook.path, &[("WebHook-Request-Origin", "eventgrid.example")], "").await;
        assert_eq!((options.status, options.header("webhook-allowed-origin"), options.header("webhook-allowed-rate"), options.header("allow")), (200, "eventgrid.example", "*", "POST"));
        assert_eq!(contact(&env, hook, "HEAD", "", &[], "").await, nothing(200));
        assert_eq!(note(&env, hook.id).await, "Address checked by the site");
        // Where the address is the proof, a plain `GET` is a call.
        if hook.id == given.id {
            assert_eq!(contact(&env, hook, "GET", "", &[], "").await, nothing(200));
        }
        let twitch = [("Twitch-Eventsub-Message-Type", "webhook_callback_verification")];
        assert_eq!(contact(&env, hook, "POST", "", &twitch, r#"{"challenge":"pogchamp-kappa-360noscope-vohiyo","subscription":{}}"#).await, text("pogchamp-kappa-360noscope-vohiyo"));
        assert_eq!(contact(&env, hook, "POST", "", &[], r#"{"token":"t","challenge":"3eZbrw1a","type":"url_verification"}"#).await, as_json(r#"{"challenge":"3eZbrw1a"}"#));
        assert_eq!(contact(&env, hook, "POST", "", &[], r#"{"challenge":"only"}"#).await, as_json(r#"{"challenge":"only"}"#));
    }
    let long = "a".repeat(1025);
    let longest = "a".repeat(1024);
    assert_eq!(contact(&env, &given, "GET", &format!("?challenge={longest}"), &[], "").await, text(&longest));
    assert_eq!(contact(&env, &given, "GET", &format!("?challenge={long}"), &[], "").await, nothing(200));
    assert_eq!(contact(&env, &given, "POST", &format!("?validationToken={long}"), &[], "").await.0, 401);
    // A call that only looks like one is refused without proof.
    assert_eq!(contact(&env, &given, "POST", "", &[], r#"{"challenge":"x","more":1}"#).await.0, 401);
    assert_eq!(contact(&env, &given, "PUT", "", &[], r#"{"challenge":"only"}"#).await.0, 401);
    assert_eq!(contact(&env, &given, "POST", "", &[("X-Hook-Secret", "asana")], "").await.0, 401, "a secret is kept for a pasted one alone");
    assert_eq!(contact(&env, &given, "POST", "", &[], r#"{"verification_token":"secret_1"}"#).await.0, 401);
    assert_eq!(contact(&env, &given, "POST", "", &[("X-GitHub-Event", "ping")], "{}").await.0, 401, "a ping needs its proof");
    assert_eq!(contact(&env, &address, "POST", "", &[("X-GitHub-Event", "ping")], "{}").await, nothing(200), "the token is the proof");
    let right = format!("sha256={}", sha256(&given.secret, "{}"));
    assert_eq!(contact(&env, &given, "POST", "", &[("X-GitHub-Event", "ping"), ("X-Hub-Signature-256", &right)], "{}").await, nothing(200));
    assert_eq!(note(&env, given.id).await, "Address checked by the site");
}

#[tokio::test]
async fn a_secret_a_site_sends_is_kept_the_first_time_alone() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let asana = hook(&env, t, "waiting").await;
    sql(&env, "UPDATE listeners SET last_call = NULL").await;
    let first = send(&env, "POST", &asana.path, &[("X-Hook-Secret", "b537207f20cbfa02")], "").await;
    assert_eq!((first.status, first.header("x-hook-secret")), (200, "b537207f20cbfa02"));
    assert_eq!(note(&env, asana.id).await, "Address checked by the site, its secret is kept");
    assert_eq!(shown(&env, "GET", asana.id).await.1, "b537207f20cbfa02");
    let second = send(&env, "POST", &asana.path, &[("X-Hook-Secret", "another-one")], "").await;
    assert_eq!((second.status, second.header("x-hook-secret")), (401, ""));
    assert_eq!(shown(&env, "GET", asana.id).await.1, "b537207f20cbfa02");
    let signed = sha256("b537207f20cbfa02", BODY);
    assert_eq!(post(&env, &asana, &[("X-Hook-Signature", &signed)], BODY).await, 200);
    assert_eq!(count(&env, asana.id).await, 1);

    let notion = hook(&env, t, "waiting").await;
    let token = r#"{"verification_token":"example-verification-token"}"#;
    assert_eq!(contact(&env, &notion, "POST", "", &[], token).await, nothing(200));
    assert_eq!(shown(&env, "GET", notion.id).await.1, "example-verification-token");
    assert_eq!(contact(&env, &notion, "POST", "", &[], r#"{"verification_token":"other"}"#).await.0, 401);
    assert_eq!(shown(&env, "GET", notion.id).await.1, "example-verification-token");
    let pasted = hook(&env, t, "pasted").await;
    assert_eq!(contact(&env, &pasted, "POST", "", &[("X-Hook-Secret", "late")], "").await.0, 401);
    assert_eq!(contact(&env, &pasted, "POST", "", &[], token).await.0, 401);
    assert_eq!(shown(&env, "GET", pasted.id).await.1, "", "a pasted secret is not shown");
}

#[tokio::test]
async fn a_check_that_signs_is_answered_only_to_a_signed_call() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let secs = (now_ms() / 1000).to_string();
    let zoom_call = |token: &str| format!(r#"{{"payload":{{"plainToken":"{token}"}},"event_ts":1654503849680,"event":"endpoint.url_validation"}}"#);
    let zoom_sent = |body: &str| [("x-zm-signature", format!("v0={}", sha256(PASTED, &format!("v0:{secs}:{body}")))), ("x-zm-request-timestamp", secs.clone())];

    let zoom = hook(&env, t, "pasted").await;
    let body = zoom_call("qgg8vlvZRS6UYooatFL8Aw");
    assert_eq!(contact(&env, &zoom, "POST", "", &[], &body).await.0, 401, "unsigned, it would sign a caller's text for anyone");
    let forged = [("x-zm-signature", "v0=00"), ("x-zm-request-timestamp", secs.as_str())];
    assert_eq!(contact(&env, &zoom, "POST", "", &forged, &body).await.0, 401);
    let expected = format!(r#"{{"plainToken":"qgg8vlvZRS6UYooatFL8Aw","encryptedToken":"{}"}}"#, sha256(PASTED, "qgg8vlvZRS6UYooatFL8Aw"));
    assert_eq!(contact(&env, &zoom, "POST", "", &borrowed(&zoom_sent(&body)), &body).await, as_json(&expected));
    assert_eq!(row(&env, zoom.id).await.proof_seen.as_deref(), Some("x-zm-signature"));
    for token in ["v0:1:x", "{body}", "", "a.b", &"a".repeat(65)] {
        let body = zoom_call(token);
        assert_eq!(contact(&env, &zoom, "POST", "", &borrowed(&zoom_sent(&body)), &body).await, nothing(401), "{token}");
        assert_eq!(note(&env, zoom.id).await, "Refused: Nier does not sign this check's token");
    }

    // The published example of the endpoint verification of Standard Webhooks.
    let standard = hook(&env, t, "waiting").await;
    paste(&env, standard.id, "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").await;
    let challenge = "0njH7N3kV5eXPB+/eh+eoA2Ahvz2JgNp0iC/BLOl6yM=";
    assert_eq!(contact(&env, &standard, "POST", "", &[("webhook-challenge", challenge)], "{}").await.0, 401);
    let key = [0x31u8, 0xf2, 0x90, 0xf6, 0xbf, 0x06, 0x29, 0x8a, 0xab, 0x4f, 0x08, 0xd4, 0x3c, 0x3f, 0x08, 0x2c, 0xf6, 0x48, 0xa3, 0x62, 0xda, 0x2d, 0xa4, 0xb0];
    let signature = format!("v1,{}", base64(&tag(hmac::HMAC_SHA256, &key, &format!("msg_1.{secs}.{{}}"))));
    sql(&env, "UPDATE listeners SET last_call = NULL").await;
    let sent = [("webhook-id", "msg_1"), ("webhook-timestamp", secs.as_str()), ("webhook-signature", signature.as_str()), ("webhook-challenge", challenge)];
    let answer = send(&env, "POST", &standard.path, &sent, "{}").await;
    assert_eq!((answer.status, answer.header("webhook-challenge-response")), (200, "v1,2WoO4Z1kjgoudcvk4PX/8LDD6FNJDEUHMtYqZpNx/FA="));
    assert_eq!(count(&env, standard.id).await, 0);

    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let discord = hook(&env, t, "waiting").await;
    paste(&env, discord.id, &hex::encode(pair.public_key().as_ref())).await;
    let ping = r#"{"version":1,"application_id":"1","type":0}"#;
    let signature = hex::encode(pair.sign(format!("{secs}{ping}").as_bytes()).as_ref());
    let sent = [("X-Signature-Ed25519", signature.as_str()), ("X-Signature-Timestamp", secs.as_str())];
    assert_eq!(contact(&env, &discord, "POST", "", &[], ping).await.0, 401);
    assert_eq!(contact(&env, &discord, "POST", "", &sent, ping).await, nothing(204));
    let event = r#"{"type":1}"#;
    let signature = hex::encode(pair.sign(format!("{secs}{event}").as_bytes()).as_ref());
    assert_eq!(post(&env, &discord, &[("X-Signature-Ed25519", &signature), ("X-Signature-Timestamp", &secs)], event).await, 200);
    assert_eq!(count(&env, discord.id).await, 1);
}

#[tokio::test]
async fn svix_names_are_the_standards_and_the_two_families_are_never_mixed() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let secret = format!("whsec_{}", base64(KEY.as_bytes()));
    let secs = (now_ms() / 1000).to_string();
    let signature = |id: &str| format!("v1,{}", base64(&tag(hmac::HMAC_SHA256, KEY.as_bytes(), &format!("{id}.{secs}.{BODY}"))));
    let signed = signature("msg_1");

    let by_hand = |header: &str, family: &str| json!({"check": {"header": header, "kind": "sha256", "text": format!("{{{family}-id}}.{{time:{family}-timestamp}}.{{body}}")}});
    for (family, patch) in [("svix", json!({})), ("svix", by_hand("Svix-Signature", "svix")), ("webhook", by_hand("webhook-signature", "webhook"))] {
        let hook = hook_in(&env, t, "waiting", patch.clone()).await;
        paste(&env, hook.id, &secret).await;
        let [id, time, header] = ["id", "timestamp", "signature"].map(|part| format!("{family}-{part}"));
        let sent = [(id.as_str(), "msg_1"), (time.as_str(), secs.as_str()), (header.as_str(), signed.as_str())];
        assert_eq!(post(&env, &hook, &sent, BODY).await, 200, "{family} {patch}: {}", note(&env, hook.id).await);
        // The other family's id added to the same call gives no second signal.
        let other = if family == "svix" { "webhook-id" } else { "svix-id" };
        let added = [sent[0], sent[1], sent[2], (other, "msg_2")];
        assert_eq!(post(&env, &hook, &added, BODY).await, 200);
        assert_eq!(count(&env, hook.id).await, 1, "{family} {patch}");
    }

    let row = pasted_row(&env).await;
    let now = now_ms();
    let mixed = [("svix-signature", signed.as_str()), ("webhook-id", "msg_1"), ("webhook-timestamp", secs.as_str())];
    assert_eq!(check(&row, &secret, &mixed, URL, BODY, now), Err(Refused::Missing("svix-id".into())));
    let mixed = [("webhook-signature", signed.as_str()), ("svix-id", "msg_1"), ("svix-timestamp", secs.as_str())];
    assert_eq!(check(&row, &secret, &mixed, URL, BODY, now), Err(Refused::Missing("webhook-id".into())));
    let half = [("svix-signature", signed.as_str()), ("svix-id", "msg_1"), ("webhook-timestamp", secs.as_str())];
    assert_eq!(check(&row, &secret, &half, URL, BODY, now), Err(Refused::Missing("svix-timestamp".into())));
}

#[tokio::test]
async fn an_ed25519_signature_replaces_what_the_same_public_key_proved_as_a_secret() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let public = hex::encode(pair.public_key().as_ref());
    let secs = (now_ms() / 1000).to_string();
    let signature = hex::encode(pair.sign(format!("{secs}{BODY}").as_bytes()).as_ref());
    let discord = [("X-Signature-Ed25519", signature.as_str()), ("X-Signature-Timestamp", secs.as_str())];
    let hmac_of_the_key = format!("sha256={}", sha256(&public, BODY));
    let forged = [("X-Hub-Signature-256", hmac_of_the_key.as_str())];

    let hook = hook(&env, t, "waiting").await;
    paste(&env, hook.id, &public).await;
    // Sites do give HMAC secrets of 64 hex characters.
    assert_eq!(post(&env, &hook, &forged, BODY).await, 200);
    let wrong = [("X-Signature-Ed25519", "00"), ("X-Signature-Timestamp", secs.as_str()), forged[0]];
    assert_eq!(post(&env, &hook, &wrong, BODY).await, 401);
    assert_eq!(row(&env, hook.id).await.proof_seen.as_deref(), Some("X-Hub-Signature-256"));
    assert_eq!(post(&env, &hook, &discord, BODY).await, 200);
    assert_eq!(row(&env, hook.id).await.proof_seen.as_deref(), Some("X-Signature-Ed25519"));
    assert_eq!(post(&env, &hook, &forged, BODY).await, 401, "an HMAC never replaces Ed25519");
    assert_eq!(row(&env, hook.id).await.proof_seen.as_deref(), Some("X-Signature-Ed25519"));
    // Nor does one that was checked before the signature was kept.
    assert!(!hq::proved(&env.state.pool, hook.id, 1, "X-Hub-Signature-256", false).await.unwrap());
    assert_eq!(count(&env, hook.id).await, 2);

    let both = [discord[0], discord[1], forged[0]];
    let fresh = self::hook(&env, t, "waiting").await;
    paste(&env, fresh.id, &public).await;
    assert_eq!(post(&env, &fresh, &both, BODY).await, 200);
    assert_eq!(row(&env, fresh.id).await.proof_seen.as_deref(), Some("X-Signature-Ed25519"));

    // Any other secret keeps its first signature.
    let other = self::hook(&env, t, "pasted").await;
    assert_eq!(post(&env, &other, &[("X-Hub-Signature-256", &format!("sha256={}", sha256(PASTED, BODY)))], BODY).await, 200);
    assert_eq!(post(&env, &other, &discord, BODY).await, 401);
    assert_eq!(row(&env, other.id).await.proof_seen.as_deref(), Some("X-Hub-Signature-256"));
}

#[tokio::test]
async fn the_header_names_of_a_note_are_letters_digits_and_hyphens_cut_short() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    let long = "x".repeat(60);
    assert_eq!(post(&env, &hook, &[("x-run.this_now!*", "1"), (&long, "1"), ("__", "1")], BODY).await, 401);
    assert_eq!(note(&env, hook.id).await, format!("Refused: no proof. Headers received: x-runthisnow, {}", "x".repeat(40)));
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn no_secret_token_or_received_text_is_logged_told_or_noted() {
    let env = env().await;
    let lines = Lines::default();
    let writer = lines.clone();
    let _logged = tracing::subscriber::set_default(tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(move || writer.clone()).finish());
    let (_, t) = thread(&env, "shop").await;
    let given = hook(&env, t, "given").await;
    let address = hook(&env, t, "address").await;
    let pasted = hook(&env, t, "pasted").await;
    let mut stream = env.state.bus.subscribe();
    let received = "RECEIVED-WORDS-4411";
    let body = format!(r#"{{"text":"{received}","echo":["{}","{}","{PASTED}"]}}"#, given.secret, address.secret);
    let signed = sha256(PASTED, &body);
    let calls = [
        (&given, vec![("X-Gitlab-Token", given.secret.as_str()), ("x-note", received)], 200),
        (&given, vec![("X-Gitlab-Token", received)], 401),
        (&given, vec![("X-Hub-Signature-256", received)], 401),
        (&address, vec![("x-note", received)], 200),
        (&pasted, vec![("X-Hook-Signature", signed.as_str())], 200),
    ];
    let mut outside = String::new();
    for (hook, sent, status) in calls {
        let answer = send(&env, "POST", &format!("{}?q={received}", hook.path), &sent, body.clone()).await;
        assert_eq!(answer.status, status);
        outside.push_str(answer.text());
        outside.push_str(&note(&env, hook.id).await);
    }
    std::fs::write(env.state.config.hook_secrets_path(), format!("broken {PASTED}")).unwrap();
    let broken = send(&env, "POST", &pasted.path, &[("X-Hook-Signature", &signed)], body.clone()).await;
    assert_eq!((broken.status, broken.body.len()), (500, 0), "what went wrong is not for the caller");

    let said: String = std::iter::from_fn(|| stream.try_recv().ok()).map(|m| serde_json::to_string(&m).unwrap()).collect();
    let logged = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("a webhook call was not taken") && said.contains("listeners"), "{said}");
    for (place, held) in [("logs", &logged), ("stream", &said), ("answers and notes", &outside)] {
        for secret in [given.secret.as_str(), address.secret.as_str(), PASTED, received] {
            assert!(secret.len() >= 16 && !held.contains(secret), "{place} holds {secret}");
        }
    }
    let kept: Vec<String> = sqlx::query_scalar("SELECT coalesce(body, '') || summary FROM listener_signals ORDER BY id").fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(kept.len(), 3);
    for (row, secrets) in kept.iter().zip([[given.secret.as_str()], [address.secret.as_str()], [PASTED]]) {
        assert!(row.contains("[private]") && !row.contains(secrets[0]), "a site that repeats its secret does not get it stored: {row}");
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// The status of a real request to the port, none when nothing listens.
async fn real(port: u16, method: &str, path: &str, header: &str, body: &str) -> Option<u16> {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let request = format!("{method} {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: {}\r\n{header}\r\n{body}", body.len());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    Some(answer.split(' ').nth(1).unwrap().parse().unwrap())
}

async fn address_now(env: &Env) -> (String, Value) {
    let (s, v) = env.call("GET", "/api/hook-address", None).await;
    assert_eq!(s, 200, "{v}");
    (v["status"].as_str().unwrap().to_string(), v["error"].clone())
}

#[tokio::test]
async fn the_outside_port_is_open_only_with_an_address_and_serves_webhooks_alone() {
    let mut env = env().await;
    let mut config = (*env.state.config).clone();
    config.http_addr = "127.0.0.1:7999".into();
    env.state.config = Arc::new(config);
    let (_, v) = env.call("GET", "/api/hook-address", None).await;
    assert_eq!(v["app_port"], 7999, "{v}");
    let port = free_port();
    env.state.hook_port = Arc::new(HookPort::new(port));
    let (_, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    env.state.hook_port.apply(&env.state).await;
    assert_eq!(env.state.hook_port.status(), HookStatus::Closed);
    assert_eq!(real(port, "GET", &hook.path, "", "").await, None);

    let (s, v) = env.call("PUT", "/api/hook-address", Some(json!({"url": "https://hooks.example.com/nier"}))).await;
    assert_eq!((s.as_u16(), &v["status"], &v["port"]), (200, &json!("open"), &json!(port)), "{v}");
    let right = format!("x-gitlab-token: {}\r\n", hook.secret);
    assert_eq!(real(port, "POST", &hook.path, &right, BODY).await, Some(200));
    assert_eq!(count(&env, hook.id).await, 1);
    for path in ["/", "/api/health", "/api/topics", "/auth/sso", "/hook", "/hook/0000000000000000"] {
        assert_eq!(real(port, "GET", path, "", "").await, Some(404), "{path}");
    }
    // {url} is the address as the window shows it: the outside one.
    let outside = format!("https://hooks.example.com/nier/hook/{}", hook.hook_id);
    let square = base64(&tag(hmac::HMAC_SHA256, hook.secret.as_bytes(), &format!("{outside}{BODY}")));
    assert_eq!(post(&env, &hook, &[("x-square-hmacsha256-signature", &square)], BODY).await, 200);

    assert_eq!(env.call("DELETE", "/api/hook-address", None).await.0, 204);
    assert_eq!(env.state.hook_port.status(), HookStatus::Closed);
    assert_eq!(real(port, "GET", &hook.path, "", "").await, None);
}

async fn told(stream: &mut tokio::sync::broadcast::Receiver<StreamMsg>, topic: i64) {
    let ours = async { while !matches!(stream.recv().await.unwrap(), StreamMsg::Listeners { topic_id } if topic_id == topic) {} };
    tokio::time::timeout(Duration::from_secs(5), ours).await.expect("the windows are told");
}

#[tokio::test]
async fn a_taken_port_is_told_and_opened_once_it_is_free() {
    let mut env = env().await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    env.state.hook_port = Arc::new(HookPort::retrying_every(port, Duration::from_millis(50)));
    let (topic, thread) = thread(&env, "shop").await;
    hook(&env, thread, "given").await;
    let file = json!({"name": "Prices", "source": "file", "target": env.dir.path().join("prices.csv"), "effect": "prompt", "effect_text": "Look.", "with_text": false});
    assert_eq!(env.call("POST", &format!("/api/threads/{thread}/listeners"), Some(file)).await.0, 200);
    let port_errors = async || {
        let (_, v) = env.call("GET", &format!("/api/topics/{topic}/listeners"), None).await;
        v["listeners"].as_array().unwrap().iter().map(|l| l["port_error"].clone()).collect::<Vec<_>>()
    };
    let mut stream = env.state.bus.subscribe();
    let (s, v) = env.call("PUT", "/api/hook-address", Some(json!({"url": "https://hooks.example.com"}))).await;
    assert_eq!((s.as_u16(), &v["status"]), (200, &json!("error")), "{v}");
    told(&mut stream, topic).await;
    assert_eq!(address_now(&env).await, ("error".into(), json!(format!("Port {port} is taken"))));
    assert_eq!(port_errors().await, [json!(format!("Port {port} is taken")), Value::Null], "a webhook alone says it");
    let mut stream = env.state.bus.subscribe();
    drop(taken);
    told(&mut stream, topic).await;
    assert_eq!(env.state.hook_port.status(), HookStatus::Open);
    assert_eq!(address_now(&env).await, ("open".into(), Value::Null));
    assert_eq!(port_errors().await, [Value::Null, Value::Null]);
    assert_eq!(real(port, "GET", "/", "", "").await, Some(404));
    assert_eq!(env.call("DELETE", "/api/hook-address", None).await.0, 204);
    assert_eq!(real(port, "GET", "/", "", "").await, None);
}

#[tokio::test]
async fn a_get_is_a_signal_where_the_address_is_the_proof() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let patch = json!({"field": "status", "field_values": ["failed"]});
    let watched = hook_in(&env, t, "address", patch.clone()).await;
    let all = hook(&env, t, "address").await;
    let given = hook_in(&env, t, "given", patch).await;
    for (query, said) in [("?status=failed&build=7", "Signal received"), ("?status=passed", "No signal: status is not one of the values"), ("", "No signal: status is absent")] {
        let answer = send(&env, "GET", &format!("{}{query}", watched.path), &[], "").await;
        assert_eq!((answer.status, answer.text(), note(&env, watched.id).await.as_str()), (200, "", said), "{query}");
    }
    assert_eq!(signals(&env, watched.id).await, [("status = failed".to_string(), Some("empty".to_string()))]);
    assert_eq!(send(&env, "GET", &all.path, &[], "").await.status, 200);
    assert_eq!(signals(&env, all.id).await, [("empty".to_string(), Some("empty".to_string()))]);
    for check in ["?challenge=abc", "?hub.challenge=123", "?validationToken=abc"] {
        assert_eq!(send(&env, "GET", &format!("{}{check}", all.path), &[], "").await.status, 200, "{check}");
    }
    assert_eq!(send(&env, "HEAD", &all.path, &[], "").await.status, 200);
    assert_eq!(count(&env, all.id).await, 1, "a site's check is not a signal");
    let right = [("X-Gitlab-Token", given.secret.as_str())];
    assert_eq!(send(&env, "GET", &format!("{}?status=failed", given.path), &right, "").await.status, 200);
    assert_eq!(count(&env, given.id).await, 0);
}

#[tokio::test]
async fn a_long_body_is_read_only_once_proved() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    let padded = format!(r#"{{"type":"url_verification","challenge":"abc","pad":"{}"}}"#, "x".repeat(16 * 1024));
    assert_eq!(post(&env, &hook, &[], &padded).await, 401);
}

fn never_ending(path: &str, sent: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder().method("POST").uri(path);
    for (name, value) in sent {
        request = request.header(*name, *value);
    }
    request.body(Body::from_stream(futures_util::stream::pending::<Result<Vec<u8>, std::io::Error>>())).unwrap()
}

#[tokio::test]
async fn slow_callers_without_proof_leave_room_and_get_less_time() {
    let env = env().await;
    let (_, t) = thread(&env, "shop").await;
    let attacked = hook(&env, t, "given").await;
    let other = hook(&env, t, "given").await;
    let slow: Vec<_> = (0..WEBHOOK_BODIES_AT_ONCE).map(|_| tokio::spawn(env.app().oneshot(never_ending(&attacked.path, &[])))).collect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = std::time::Instant::now();
    let signature = sha256(&other.secret, BODY);
    assert_eq!(post(&env, &other, &[("X-Hub-Signature-256", &signature)], BODY).await, 200, "another listener");
    assert_eq!(post(&env, &attacked, &[("X-Gitlab-Token", &attacked.secret)], BODY).await, 200, "a caller that shows the secret");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());

    let shown = tokio::spawn(env.app().oneshot(never_ending(&attacked.path, &[("X-Gitlab-Token", &attacked.secret)])));
    tokio::time::sleep(Duration::from_millis(500)).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(9)).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let cut = slow.iter().filter(|call| call.is_finished()).count();
    assert!(cut >= 4, "{cut} slow callers cut after 9 s");
    assert!(!shown.is_finished(), "one that shows the secret keeps the whole minute");
    shown.abort();
    slow.iter().for_each(|call| call.abort());
}

#[tokio::test]
async fn the_latest_call_is_the_one_shown_and_a_stranger_writes_once_a_second() {
    let env = env().await;
    let (topic, t) = thread(&env, "shop").await;
    let hook = hook(&env, t, "given").await;
    let shown = async || {
        let (_, v) = env.call("GET", &format!("/api/topics/{topic}/listeners"), None).await;
        v["listeners"][0]["last_call_note"].as_str().unwrap().to_string()
    };
    assert_eq!(post(&env, &hook, &[], BODY).await, 401);
    let right = [("X-Gitlab-Token", hook.secret.as_str())];
    assert_eq!(send_now(&env, "POST", &hook.path, &right, BODY).await.status, 200);
    assert_eq!(note(&env, hook.id).await, "Signal received", "a proven call is written whatever came before");
    assert_eq!(shown().await, "Signal received");
    let written = row(&env, hook.id).await.last_call;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let wrong = [("X-Hub-Signature-256", "sha256=00")];
    assert_eq!(send_now(&env, "POST", &hook.path, &wrong, BODY).await.status, 401);
    assert_eq!(row(&env, hook.id).await.last_call, written, "no write for a stranger within the second");
    assert_eq!(shown().await, "Refused: the signature is wrong");
}
