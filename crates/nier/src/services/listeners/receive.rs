//! A call to a webhook's address: which listener it is for, what proves it, and the signal it gives.
use super::first_contact::{self, Contact, Reply, Request};
use super::verify::{self, Call, Proof};
use super::{FIRST_CONTACT_BYTES, NewSignal, WEBHOOK_BODIES_AT_ONCE, WEBHOOK_BODY_WAIT, WEBHOOK_UNPROVEN_BODY_TIMEOUT, WEBHOOK_UNPROVEN_PER_LISTENER, body, pasted, publish, record, secret};
use crate::AppState;
pub use crate::db::listeners::ListenerRow;
use crate::db::listeners::{self as q, hook as hq};
use crate::db::now_ms;
use crate::error::ServiceResult;
use crate::services::{auth, redact};
use crate::util::sync::lock;
use axum::http::{HeaderMap, Method, StatusCode, header};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit};
use crate::util::said::shown;

/// A caller slower than this would keep one of the places for bodies for ever.
pub const BODY_READ_TIMEOUT: Duration = Duration::from_secs(60);
const DELIVERY_HEADERS: [&str; 7] = ["webhook-id", "svix-id", "idempotency-key", "x-github-delivery", "x-shopify-webhook-id", "shopify-webhook-id", "twitch-eventsub-message-id"];

pub struct State {
    /// Bodies read and checked at once.
    pub bodies: Semaphore,
    /// Bodies of one listener read at once from callers yet to prove themselves.
    unproven: Mutex<HashMap<i64, Arc<Semaphore>>>,
    /// The last call of each listener, when and what: the row misses the calls it did not write.
    last: Mutex<HashMap<i64, (i64, String)>>,
}

impl Default for State {
    fn default() -> Self {
        Self { bodies: Semaphore::new(WEBHOOK_BODIES_AT_ONCE), unproven: Mutex::default(), last: Mutex::default() }
    }
}

pub struct Received<'a> {
    pub method: &'a Method,
    pub query: &'a str,
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
}

/// The listener of this address; none for an unknown or wrong one, and for a listener that does not listen.
pub async fn find(state: &AppState, hook_id: &str, token: Option<&str>) -> ServiceResult<Option<ListenerRow>> {
    let Some(id) = hq::listening(&state.pool, hook_id).await? else { return Ok(None) };
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(None) };
    let right = match (row.proof.as_deref(), token) {
        (Some("address"), Some(token)) => auth::constant_time_eq(token, &secret::token(state, hook_id, row.secret_no)?),
        (Some("given" | "pasted"), None) => true,
        _ => false,
    };
    Ok(right.then_some(row))
}

/// Whether the caller shows it knows the secret before its body is read: by the address, or in a header.
pub fn shown(state: &AppState, row: &ListenerRow, headers: &HeaderMap) -> ServiceResult<bool> {
    // `find` has compared the token.
    if row.proof.as_deref() == Some("address") {
        return Ok(true);
    }
    let secret = secret_of(state, row, row.hook_id.as_deref().unwrap_or_default())?;
    Ok(secret.is_some_and(|secret| verify::shows_secret(row, &secret, headers)))
}

pub struct Place<'a> {
    _all: SemaphorePermit<'a>,
    own: Option<OwnedSemaphorePermit>,
    /// How long the body may take to come.
    pub wait: Duration,
}

impl Place<'_> {
    /// The body is in: the listener's place goes to its next caller.
    pub fn read(&mut self) {
        self.own = None;
    }
}

/// A place to read a body; none when all stayed taken. A caller yet to prove itself takes one of its listener's too.
pub async fn place(state: &AppState, listener_id: i64, shown: bool) -> Option<Place<'_>> {
    let receive = &state.listeners.receive;
    let own = (!shown).then(|| lock(&receive.unproven).entry(listener_id).or_insert_with(|| Arc::new(Semaphore::new(WEBHOOK_UNPROVEN_PER_LISTENER))).clone());
    let taken = async {
        let own = match own {
            Some(own) => Some(own.acquire_owned().await.ok()?),
            None => None,
        };
        let wait = if own.is_some() { WEBHOOK_UNPROVEN_BODY_TIMEOUT } else { BODY_READ_TIMEOUT };
        Some(Place { _all: receive.bodies.acquire().await.ok()?, own, wait })
    };
    tokio::time::timeout(WEBHOOK_BODY_WAIT, taken).await.ok()?
}

/// What became of the last call. A call without proof is written once a second at most: a stranger costs no more.
/// Never a word of what was received but header names.
pub async fn note(state: &AppState, row: &ListenerRow, note: &str, proven: bool) -> ServiceResult<()> {
    let now = now_ms();
    lock(&state.listeners.receive.last).insert(row.id, (now, note.to_string()));
    if hq::note(&state.pool, row.id, note, now, proven).await? {
        publish(state, row.thread_id).await?;
    }
    Ok(())
}

/// Puts the latest call on a row that missed it.
pub fn latest(state: &AppState, row: &mut ListenerRow) {
    if let Some((at, note)) = lock(&state.listeners.receive.last).get(&row.id)
        && row.last_call.is_none_or(|written| *at >= written)
    {
        row.last_call = Some(*at);
        row.last_call_note = Some(note.clone());
    }
}

/// For a listener that changed its source: its calls are no longer its own.
pub fn forget(state: &AppState, listener_id: i64) {
    lock(&state.listeners.receive.last).remove(&listener_id);
}

fn secret_of(state: &AppState, row: &ListenerRow, hook_id: &str) -> ServiceResult<Option<String>> {
    Ok(match row.proof.as_deref() {
        Some("given") => Some(secret::given(state, hook_id, row.secret_no)?),
        Some("pasted") => pasted::get(state, hook_id)?.map(|kept| kept.secret),
        _ => None,
    })
}

async fn url(state: &AppState, hook_id: &str) -> ServiceResult<String> {
    let base = q::hook_address(&state.pool).await?.unwrap_or_else(|| secret::local_base(state));
    Ok(format!("{base}/hook/{hook_id}"))
}

/// The call of a listener `find` gave.
pub async fn take(state: &AppState, row: &ListenerRow, received: Received<'_>) -> ServiceResult<Reply> {
    let hook_id = row.hook_id.as_deref().unwrap_or_default();
    let secret = secret_of(state, row, hook_id)?;
    let content_type = received.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    // Parsed before the proof only when small: a long body costs many times its size.
    let early = (received.body.len() <= FIRST_CONTACT_BYTES).then(|| body::read(content_type, received.body));
    let request = Request { method: received.method, query: received.query, headers: received.headers, content: early.as_ref() };
    let awaits = row.proof.as_deref() == Some("pasted") && secret.is_none();
    if let Some(contact) = first_contact::unproven(&request, awaits, row.proof.as_deref() == Some("address")) {
        return first(state, row, hook_id, contact).await;
    }
    let url = url(state, hook_id).await?;
    let call = Call { headers: received.headers, url: &url, body: received.body, now_ms: now_ms() };
    let proof = match prove(row, secret.as_deref(), &call) {
        Ok(proof) => proof,
        Err(why) => {
            note(state, row, &why, false).await?;
            return Ok(Reply::empty(StatusCode::UNAUTHORIZED));
        }
    };
    proved(state, row, &proof).await?;
    let content = early.unwrap_or_else(|| body::read(content_type, received.body));
    let request = Request { method: received.method, query: received.query, headers: received.headers, content: Some(&content) };
    let signed_elsewhere = row.proof.as_deref() == Some("address") && verify::signs(received.headers);
    let said = |text: &str| if signed_elsewhere { format!("{text}. This site signs its calls: it can be checked") } else { text.to_string() };
    if let Some(answer) = first_contact::proven(&request, &proof, secret.as_deref()) {
        return match answer {
            Ok(reply) => {
                note(state, row, &said(shown!("Address checked by the site")), true).await?;
                Ok(reply)
            }
            Err(why) => {
                note(state, row, why, true).await?;
                Ok(Reply::empty(StatusCode::UNAUTHORIZED))
            }
        };
    }
    let outcome = signal(state, row, &content, &received, secret.as_deref(), &proof).await?;
    note(state, row, &said(&outcome), true).await?;
    Ok(Reply::empty(StatusCode::OK))
}

async fn first(state: &AppState, row: &ListenerRow, hook_id: &str, contact: Contact) -> ServiceResult<Reply> {
    let mut said = shown!("Address checked by the site");
    if let Some(sent) = contact.keep
        && pasted::keep_first(state, hook_id, &sent)?
    {
        q::forget_proof(&state.pool, row.id).await?;
        publish(state, row.thread_id).await?;
        said = shown!("Address checked by the site, its secret is kept");
    }
    note(state, row, said, false).await?;
    Ok(contact.reply)
}

fn prove(row: &ListenerRow, secret: Option<&str>, call: &Call) -> Result<Proof, String> {
    // `find` has compared the token.
    if row.proof.as_deref() == Some("address") {
        return Ok(Proof::Secret);
    }
    let secret = secret.ok_or(shown!("Refused: no secret pasted yet"))?;
    verify::check(row, secret, call).map_err(|refused| refused.note())
}

/// Keeps what proved itself: a signature fixes the way, a secret sent as it is does not.
async fn proved(state: &AppState, row: &ListenerRow, proof: &Proof) -> ServiceResult<()> {
    let by = match (row.proof.as_deref(), proof) {
        (Some("address"), _) => "address",
        (_, Proof::Signature(header)) => header,
        (_, Proof::Secret) => return Ok(()),
    };
    if hq::proved(&state.pool, row.id, row.secret_no, by, by == verify::ED25519_HEADER).await? {
        publish(state, row.thread_id).await?;
    }
    Ok(())
}

/// The id of the Standard Webhooks family that signed, never the other's: it could be added to a recorded call.
fn delivery(headers: &HeaderMap, proof: &Proof) -> Option<String> {
    let signer = |name: &str| matches!(proof, Proof::Signature(by) if by.eq_ignore_ascii_case(name));
    let names: &[&str] = if signer("webhook-signature") {
        &["webhook-id"]
    } else if signer("svix-signature") {
        &["svix-id"]
    } else {
        &DELIVERY_HEADERS
    };
    names.iter().find_map(|name| headers.get(*name)).map(|id| auth::hash(&String::from_utf8_lossy(id.as_bytes())))
}

/// Stores the signal if the condition is true, and says what was done.
async fn signal(state: &AppState, row: &ListenerRow, content: &body::Content, received: &Received<'_>, secret: Option<&str>, proof: &Proof) -> ServiceResult<String> {
    let values: Vec<String> = row.field_values.as_deref().and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
    // A `GET` has its fields in the address.
    let queried = (*received.method == Method::GET).then(|| body::Content::Form(body::pairs(received.query)));
    let summary = match row.field.as_deref() {
        None => content.summary(received.body.len()),
        Some(field) => match queried.as_ref().unwrap_or(content).matched(field, &values) {
            Ok(summary) => summary,
            Err(why) => return Ok(why),
        },
    };
    // A site may repeat in its body the secret or the address it was given.
    let mut text = content.text(received.body);
    let token = match row.proof.as_deref() {
        Some("address") => Some(secret::token(state, row.hook_id.as_deref().unwrap_or_default(), row.secret_no)?),
        _ => None,
    };
    for hidden in secret.into_iter().chain(token.as_deref()) {
        text = text.replace(hidden, redact::MARK);
    }
    let stored = record(state, row, NewSignal { summary, body: Some(text), delivery: delivery(received.headers, proof) }).await?;
    Ok(if stored.is_some() { shown!("Signal received") } else { shown!("No signal: this delivery was received already") }.to_string())
}
