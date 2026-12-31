//! Whether a call proves itself: a signature of the site's scheme, or the secret as it is.
use crate::db::listeners::ListenerRow;
use crate::services::auth;
use crate::services::capture::page;
use axum::http::{HeaderMap, header};
use ring::{hmac, signature};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use crate::util::said::shown;

pub const TIME_WINDOW_MS: i64 = 5 * 60 * 1000;
/// A time in digits below this is in seconds, from it on in milliseconds.
const SECONDS_BELOW: i64 = 100_000_000_000;
/// Headers every call has: they would hide the ones that could hold a proof.
const ORDINARY: [header::HeaderName; 7] = [header::ACCEPT, header::ACCEPT_ENCODING, header::CONNECTION, header::CONTENT_LENGTH, header::CONTENT_TYPE, header::HOST, header::USER_AGENT];
/// Header names are the caller's words: a note holds this many characters of them at most.
const NAMES_MAX_CHARS: usize = 300;
const NAME_MAX_CHARS: usize = 40;
pub const ED25519_HEADER: &str = "X-Signature-Ed25519";
const NAMES_FOLLOW: &str = ". Headers received: ";

/// A note without the header names it holds: they are the caller's words, which no agent reads.
pub fn without_names(note: &str) -> &str {
    note.split_once(NAMES_FOLLOW).map_or(note, |(why, _)| why)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sha256,
    Sha1,
    Sha512,
    Ed25519,
}

impl Kind {
    fn of(name: &str) -> Option<Kind> {
        match name {
            "sha256" => Some(Kind::Sha256),
            "sha1" => Some(Kind::Sha1),
            "sha512" => Some(Kind::Sha512),
            "ed25519" => Some(Kind::Ed25519),
            _ => None,
        }
    }

    fn signature_len(self) -> usize {
        match self {
            Kind::Sha1 => 20,
            Kind::Sha256 => 32,
            Kind::Sha512 | Kind::Ed25519 => 64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    AsText,
    Base64AfterWhsec,
    HexPublic,
}

pub struct Scheme<'a> {
    /// The header that carries the signature.
    pub header: &'a str,
    /// What the site signs, with `{body}`, `{url}`, `{NAME}` and `{time:NAME}`.
    pub text: &'a str,
    pub kind: Kind,
    pub key: Key,
    /// Only the signatures introduced by this word.
    pub only: Option<&'a str>,
}

const fn hex_of(header: &'static str, text: &'static str, kind: Kind) -> Scheme<'static> {
    Scheme { header, text, kind, key: Key::AsText, only: None }
}

pub const SCHEMES: &[Scheme<'static>] = &[
    Scheme { header: "webhook-signature", text: "{webhook-id}.{time:webhook-timestamp}.{body}", kind: Kind::Sha256, key: Key::Base64AfterWhsec, only: Some("v1") },
    Scheme { header: "svix-signature", text: "{svix-id}.{time:svix-timestamp}.{body}", kind: Kind::Sha256, key: Key::Base64AfterWhsec, only: Some("v1") },
    Scheme { header: "Stripe-Signature", text: "{time:t}.{body}", kind: Kind::Sha256, key: Key::AsText, only: Some("v1") },
    hex_of("X-Slack-Signature", "v0:{time:X-Slack-Request-Timestamp}:{body}", Kind::Sha256),
    hex_of("x-zm-signature", "v0:{time:x-zm-request-timestamp}:{body}", Kind::Sha256),
    hex_of("X-Hub-Signature-256", "{body}", Kind::Sha256),
    hex_of("X-Shopify-Hmac-Sha256", "{body}", Kind::Sha256),
    hex_of("Shopify-Hmac-Sha256", "{body}", Kind::Sha256),
    hex_of("X-Dropbox-Signature", "{body}", Kind::Sha256),
    hex_of("X-Notion-Signature", "{body}", Kind::Sha256),
    hex_of("X-Hook-Signature", "{body}", Kind::Sha256),
    hex_of("Twitch-Eventsub-Message-Signature", "{Twitch-Eventsub-Message-Id}{time:Twitch-Eventsub-Message-Timestamp}{body}", Kind::Sha256),
    hex_of("x-square-hmacsha256-signature", "{url}{body}", Kind::Sha256),
    hex_of("X-HubSpot-Signature-v3", "POST{url}{body}{time:X-HubSpot-Request-Timestamp}", Kind::Sha256),
    hex_of("X-Trello-Webhook", "{body}{url}", Kind::Sha1),
    Scheme { header: ED25519_HEADER, text: "{time:X-Signature-Timestamp}{body}", kind: Kind::Ed25519, key: Key::HexPublic, only: None },
];

pub struct Call<'a> {
    pub headers: &'a HeaderMap,
    /// The address as the window shows it.
    pub url: &'a str,
    pub body: &'a [u8],
    pub now_ms: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Proof {
    /// The header whose signature was right.
    Signature(String),
    /// The secret sent as it is.
    Secret,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Signature,
    Secret,
    Old,
    Ahead,
    Time,
    Missing(String),
    Key,
    NoProof(String),
}

impl Refused {
    pub fn note(&self) -> String {
        match self {
            Refused::Signature => shown!("Refused: the signature is wrong").into(),
            Refused::Secret => shown!("Refused: the secret is wrong").into(),
            Refused::Old => shown!("Refused: sent more than 5 minutes ago, check this computer's clock").into(),
            Refused::Ahead => shown!("Refused: dated more than 5 minutes ahead, check this computer's clock").into(),
            Refused::Time => shown!("Refused: its time cannot be read").into(),
            Refused::Missing(name) => format!("Refused: the header {name} is missing"),
            Refused::Key => shown!("Refused: the secret is not a key for this kind of signature").into(),
            Refused::NoProof(names) if names.is_empty() => shown!("Refused: no proof. No header could hold one").into(),
            Refused::NoProof(names) => format!("Refused: no proof{NAMES_FOLLOW}{names}"),
        }
    }
}

/// Whether a header of a known way of signing is there.
pub fn signs(headers: &HeaderMap) -> bool {
    SCHEMES.iter().any(|s| headers.contains_key(s.header))
}

/// For a listener whose proof is `given` or `pasted`, with the secret of that proof.
pub fn check(row: &ListenerRow, secret: &str, call: &Call) -> Result<Proof, Refused> {
    if let Some(header) = row.check_header.as_deref() {
        return by_hand(row, header, secret, call);
    }
    // A public key is 64 hex characters, as some HMAC secrets are, and anyone may know it: a signature of its private key settles it.
    let may_be_public = row.proof.as_deref() == Some("pasted") && secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit());
    if may_be_public
        && call.headers.contains_key(ED25519_HEADER)
        && let Some(scheme) = SCHEMES.iter().find(|s| s.kind == Kind::Ed25519)
    {
        return signed(scheme, secret, call);
    }
    // Once a signature proved itself, nothing weaker counts: a recorded call could pass as the body of another scheme.
    if let Some(seen) = row.proof_seen.as_deref() {
        let scheme = SCHEMES.iter().find(|s| s.header.eq_ignore_ascii_case(seen) && call.headers.contains_key(s.header));
        return match scheme {
            Some(scheme) => signed(scheme, secret, call),
            None => Err(no_proof(call.headers)),
        };
    }
    let mut found = None;
    for scheme in SCHEMES.iter().filter(|s| call.headers.contains_key(s.header)) {
        let proof = signed(scheme, secret, call)?;
        found.get_or_insert(proof);
    }
    if let Some(proof) = found {
        return Ok(proof);
    }
    if row.proof.as_deref() == Some("given") && call.headers.values().any(|value| is_secret(value.as_bytes(), secret)) {
        return Ok(Proof::Secret);
    }
    Err(no_proof(call.headers))
}

/// Whether a header holds the secret itself where that is a proof: known before the body is read.
pub fn shows_secret(row: &ListenerRow, secret: &str, headers: &HeaderMap) -> bool {
    match row.check_header.as_deref() {
        Some(header) => row.check_kind.as_deref() == Some("plain") && headers.get(header).and_then(|v| v.to_str().ok()).is_some_and(|v| auth::constant_time_eq(v, secret)),
        None => row.proof.as_deref() == Some("given") && headers.values().any(|value| is_secret(value.as_bytes(), secret)),
    }
}

fn by_hand(row: &ListenerRow, header: &str, secret: &str, call: &Call) -> Result<Proof, Refused> {
    let Some(value) = call.headers.get(header) else { return Err(no_proof(call.headers)) };
    let kind = row.check_kind.as_deref().unwrap_or_default();
    if kind == "plain" {
        let right = value.to_str().is_ok_and(|v| auth::constant_time_eq(v, secret));
        return if right { Ok(Proof::Secret) } else { Err(Refused::Secret) };
    }
    let kind = Kind::of(kind).ok_or(Refused::Key)?;
    // Under a Standard Webhooks name the secret is that standard's, base64 after `whsec_`.
    let standard = SCHEMES.iter().any(|s| s.key == Key::Base64AfterWhsec && s.header.eq_ignore_ascii_case(header));
    let key = match kind {
        Kind::Ed25519 => Key::HexPublic,
        _ if standard => Key::Base64AfterWhsec,
        _ => Key::AsText,
    };
    let scheme = Scheme { header, text: row.check_text.as_deref().unwrap_or_default(), kind, key, only: None };
    signed(&scheme, secret, call)
}

fn is_secret(value: &[u8], secret: &str) -> bool {
    let Ok(value) = std::str::from_utf8(value) else { return false };
    auth::constant_time_eq(value, secret) || value.strip_prefix("Bearer ").is_some_and(|rest| auth::constant_time_eq(rest, secret))
}

fn no_proof(headers: &HeaderMap) -> Refused {
    // Letters, digits and hyphens alone: an agent reads this note.
    let clean = |name: &str| name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(NAME_MAX_CHARS).collect::<String>();
    let names: Vec<String> = headers.keys().filter(|name| !ORDINARY.contains(name)).map(|name| clean(name.as_str())).filter(|name| !name.is_empty()).collect();
    Refused::NoProof(names.join(", ").chars().take(NAMES_MAX_CHARS).collect())
}

/// The signature first, then the times it covers.
fn signed(scheme: &Scheme, secret: &str, call: &Call) -> Result<Proof, Refused> {
    let values: Vec<&str> = call.headers.get_all(scheme.header).iter().filter_map(|v| v.to_str().ok()).collect();
    let (text, times) = signed_text(scheme.text, &values, call)?;
    let key = key_bytes(scheme.key, secret)?;
    let right = candidates(&values, scheme.only).iter().filter_map(|piece| decode(piece, scheme.kind.signature_len())).any(|tag| verifies(scheme.kind, &key, &text, &tag));
    if !right {
        return Err(Refused::Signature);
    }
    for at in times {
        if call.now_ms - at > TIME_WINDOW_MS {
            return Err(Refused::Old);
        }
        if at - call.now_ms > TIME_WINDOW_MS {
            return Err(Refused::Ahead);
        }
    }
    Ok(Proof::Signature(scheme.header.to_string()))
}

fn signed_text(template: &str, values: &[&str], call: &Call) -> Result<(Vec<u8>, Vec<i64>), Refused> {
    let (mut text, mut times) = (Vec::new(), Vec::new());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else { break };
        text.extend_from_slice(before.as_bytes());
        match name {
            "body" => text.extend_from_slice(call.body),
            "url" => text.extend_from_slice(call.url.as_bytes()),
            _ => {
                let (name, timed) = name.strip_prefix("time:").map_or((name, false), |name| (name, true));
                let value = part(values, call.headers, name).ok_or_else(|| Refused::Missing(name.to_string()))?;
                if timed {
                    times.push(millis(value).ok_or(Refused::Time)?);
                }
                text.extend_from_slice(value.as_bytes());
            }
        }
        rest = after;
    }
    text.extend_from_slice(rest.as_bytes());
    Ok((text, times))
}

fn pieces<'a>(values: &[&'a str]) -> impl Iterator<Item = &'a str> {
    values.iter().flat_map(|v| v.split([' ', ','])).filter(|p| !p.is_empty())
}

/// A `name=...` part of the signature header, else the header of that name.
fn part<'a>(values: &[&'a str], headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let in_signature = pieces(values).filter_map(|p| p.split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| v);
    in_signature.or_else(|| headers.get(name)?.to_str().ok())
}

fn candidates<'a>(values: &[&'a str], only: Option<&str>) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut before = "";
    for piece in pieces(values) {
        let after = piece.split_once('=');
        match only {
            None => out.extend([Some(piece), after.map(|(_, v)| v)].into_iter().flatten()),
            Some(word) if before == word => out.push(piece),
            Some(word) => out.extend(after.filter(|(name, _)| *name == word).map(|(_, v)| v)),
        }
        before = piece;
    }
    out
}

/// Base64 and nothing else: the reader skips what it does not know.
fn base64(text: &str) -> Option<Vec<u8>> {
    let data = text.trim_end_matches('=');
    let strict = text.len() - data.len() <= 2 && data.len() % 4 != 1 && data.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    (strict && !data.is_empty()).then(|| page::decode(data))
}

/// Hex or base64, of exactly the length of the kind.
fn decode(piece: &str, len: usize) -> Option<Vec<u8>> {
    if piece.len() == 2 * len
        && let Ok(bytes) = hex::decode(piece)
    {
        return Some(bytes);
    }
    base64(piece).filter(|bytes| bytes.len() == len)
}

pub(super) fn key_bytes(key: Key, secret: &str) -> Result<Vec<u8>, Refused> {
    match key {
        Key::AsText => Some(secret.as_bytes().to_vec()),
        Key::Base64AfterWhsec => base64(secret.strip_prefix("whsec_").unwrap_or(secret)),
        Key::HexPublic => hex::decode(secret).ok(),
    }
    .filter(|bytes| !bytes.is_empty())
    .ok_or(Refused::Key)
}

fn verifies(kind: Kind, key: &[u8], text: &[u8], tag: &[u8]) -> bool {
    let algorithm = match kind {
        Kind::Sha256 => hmac::HMAC_SHA256,
        Kind::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        Kind::Sha512 => hmac::HMAC_SHA512,
        Kind::Ed25519 => return signature::UnparsedPublicKey::new(&signature::ED25519, key).verify(text, tag).is_ok(),
    };
    hmac::verify(&hmac::Key::new(algorithm, key), text, tag).is_ok()
}

/// Seconds, milliseconds or RFC 3339, as milliseconds.
fn millis(text: &str) -> Option<i64> {
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        let n: i64 = text.parse().ok()?;
        return Some(if n < SECONDS_BELOW { n * 1000 } else { n });
    }
    let at = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}
