//! What sites send to test an address before using it. None of it is a signal.
use super::body::{Content, pairs};
use super::verify::{self, Key, Proof};
use axum::http::{HeaderMap, Method, StatusCode};
use ring::hmac;
use serde_json::{Value, json};
use crate::util::said::shown;

pub const ECHO_MAX_CHARS: usize = 1_024;
pub const ZOOM_TOKEN_MAX: usize = 64;

pub struct Reply {
    pub status: StatusCode,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Reply {
    pub fn empty(status: StatusCode) -> Self {
        Self { status, headers: Vec::new(), body: String::new() }
    }

    /// Echoed text is never read as a page.
    fn typed(content_type: &str, body: String) -> Self {
        Self { status: StatusCode::OK, headers: vec![("content-type", content_type.to_string()), ("x-content-type-options", "nosniff".to_string())], body }
    }

    fn text(body: &str) -> Self {
        Self::typed("text/plain; charset=utf-8", body.to_string())
    }

    fn json(body: &Value) -> Self {
        Self::typed("application/json", body.to_string())
    }

    fn header(name: &'static str, value: String) -> Self {
        Self { status: StatusCode::OK, headers: vec![(name, value)], body: String::new() }
    }
}

pub struct Request<'a> {
    pub method: &'a Method,
    pub query: &'a str,
    pub headers: &'a HeaderMap,
    /// None for a body too long to be read before the proof.
    pub content: Option<&'a Content>,
}

impl Request<'_> {
    fn head(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    fn json(&self) -> Option<&Value> {
        match self.content {
            Some(Content::Json(value)) if *self.method == Method::POST => Some(value),
            _ => None,
        }
    }
}

pub struct Contact {
    pub reply: Reply,
    /// The secret the site sends in this call, to be kept.
    pub keep: Option<String>,
}

fn answered(reply: Reply) -> Option<Contact> {
    Some(Contact { reply, keep: None })
}

fn short(text: &str) -> bool {
    text.chars().count() <= ECHO_MAX_CHARS
}

/// Answered without proof: the answer only repeats what was sent. `awaits` is a `pasted` listener with no secret yet.
/// Where the address is the proof, a `GET` that asks for nothing is a call like any other.
pub fn unproven(request: &Request, awaits: bool, by_address: bool) -> Option<Contact> {
    let query = pairs(request.query);
    let asked = |name: &str| query.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()).filter(|v| short(v));
    if let Some(token) = asked("validationToken") {
        return answered(Reply::text(token));
    }
    if *request.method == Method::GET {
        if let Some(challenge) = asked("hub.challenge") {
            let digits = !challenge.is_empty() && challenge.bytes().all(|b| b.is_ascii_digit());
            let plain = digits || query.iter().any(|(n, _)| n == "hub.topic");
            return answered(if plain { Reply::text(challenge) } else { Reply::json(&json!({"hub.challenge": challenge})) });
        }
        if let Some(challenge) = asked("challenge") {
            return answered(Reply::text(challenge));
        }
        if let Some(challenge) = request.head("x-okta-verification-challenge").filter(|v| short(v)) {
            return answered(Reply::json(&json!({"verification": challenge})));
        }
    }
    if *request.method == Method::OPTIONS
        && let Some(origin) = request.head("webhook-request-origin").filter(|v| short(v))
    {
        let headers = vec![("webhook-allowed-origin", origin.to_string()), ("webhook-allowed-rate", "*".to_string()), ("allow", "POST".to_string())];
        return answered(Reply { status: StatusCode::OK, headers, body: String::new() });
    }
    if *request.method == Method::HEAD || *request.method == Method::GET && !by_address {
        return answered(Reply::empty(StatusCode::OK));
    }
    posted(request, awaits)
}

fn posted(request: &Request, awaits: bool) -> Option<Contact> {
    if *request.method != Method::POST {
        return None;
    }
    let text_of = |name: &str| request.json().and_then(|j| j.get(name)).and_then(Value::as_str);
    if request.head("twitch-eventsub-message-type") == Some("webhook_callback_verification")
        && let Some(challenge) = text_of("challenge").filter(|v| short(v))
    {
        return answered(Reply::text(challenge));
    }
    let only_challenge = request.json().and_then(Value::as_object).is_some_and(|o| o.len() == 1);
    if (text_of("type") == Some("url_verification") || only_challenge)
        && let Some(challenge) = text_of("challenge").filter(|v| short(v))
    {
        return answered(Reply::json(&json!({"challenge": challenge})));
    }
    if !awaits {
        return None;
    }
    if let Some(secret) = request.head("x-hook-secret").filter(|v| !v.is_empty() && short(v)) {
        return Some(Contact { reply: Reply::header("x-hook-secret", secret.to_string()), keep: Some(secret.to_string()) });
    }
    let token = text_of("verification_token").filter(|v| !v.is_empty() && short(v))?;
    Some(Contact { reply: Reply::empty(StatusCode::OK), keep: Some(token.to_string()) })
}

fn signed_by(proof: &Proof, header: &str) -> bool {
    matches!(proof, Proof::Signature(by) if by.eq_ignore_ascii_case(header))
}

/// Answered only to a call that proved itself. `secret` is none for a proof by address. An error is a check Nier will not sign.
pub fn proven(request: &Request, proof: &Proof, secret: Option<&str>) -> Option<Result<Reply, &'static str>> {
    if *request.method != Method::POST {
        return None;
    }
    // Zoom signs its check, as its own sample expects: answering an unsigned one would sign a caller's text for anyone.
    if signed_by(proof, "x-zm-signature")
        && request.json().and_then(|j| j.get("event")).and_then(Value::as_str) == Some("endpoint.url_validation")
    {
        return Some(zoom(request, secret?));
    }
    if signed_by(proof, "webhook-signature")
        && let Some(challenge) = request.headers.get("webhook-challenge")
    {
        let key = verify::key_bytes(Key::Base64AfterWhsec, secret?).ok()?;
        return Some(Ok(standard(&key, challenge.as_bytes())));
    }
    if request.head("x-github-event") == Some("ping") {
        return Some(Ok(Reply::empty(StatusCode::OK)));
    }
    let ping = request.json().and_then(|j| j.get("type")).and_then(Value::as_i64) == Some(0);
    (ping && signed_by(proof, "x-signature-ed25519")).then(|| Ok(Reply::empty(StatusCode::NO_CONTENT)))
}

fn mac(key: &[u8], text: &[u8]) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text)
}

/// Only letters, digits, `-` and `_`: no other scheme's signed text is made of these alone and a time's colons.
fn zoom(request: &Request, secret: &str) -> Result<Reply, &'static str> {
    let token = request.json().and_then(|j| j.get("payload")?.get("plainToken")?.as_str()).unwrap_or_default();
    let fits = !token.is_empty() && token.len() <= ZOOM_TOKEN_MAX && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !fits {
        return Err(shown!("Refused: Nier does not sign this check's token"));
    }
    Ok(Reply::json(&json!({"plainToken": token, "encryptedToken": hex::encode(mac(secret.as_bytes(), token.as_bytes()).as_ref())})))
}

/// The endpoint verification of Standard Webhooks: a key derived for this use alone.
fn standard(key: &[u8], challenge: &[u8]) -> Reply {
    let derived = mac(key, b"wev-v1");
    Reply::header("webhook-challenge-response", format!("v1,{}", base64(mac(derived.as_ref(), challenge).as_ref())))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let held = chunk.iter().chain([0, 0].iter()).take(3).fold(0u32, |held, byte| held << 8 | u32::from(*byte));
        for n in 0..4 {
            out.push(if n <= chunk.len() { char::from(LETTERS[(held >> (18 - 6 * n) & 63) as usize]) } else { '=' });
        }
    }
    out
}
