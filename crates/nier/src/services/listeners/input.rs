use crate::AppState;
use crate::db::listeners::Rule;
use crate::error::{ServiceError, ServiceResult};
use crate::services::redact;
use axum::http::HeaderName;
use serde::{Deserialize, Serialize};
use std::path::Path;
use utoipa::ToSchema;
use crate::util::said::shown;

pub const NAME_MAX: usize = 60;
pub const EFFECT_MAX: usize = 4_000;
pub const EVERY_MIN: [i64; 4] = [1, 5, 15, 60];
pub const HEADER_MAX: usize = 100;
pub const SIGNED_MAX: usize = 200;

/// A proof set by hand: the header that carries it, how it is made, and the text the site signs.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct HookCheck {
    pub header: String,
    /// plain, sha256, sha1, sha512 or ed25519
    pub kind: String,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ListenerIn {
    pub name: String,
    /// webhook, command or file
    pub source: String,
    pub target: Option<String>,
    pub every_min: Option<i64>,
    pub field: Option<String>,
    pub field_values: Option<Vec<String>>,
    /// prompt or command
    pub effect: String,
    pub effect_text: String,
    pub with_text: bool,
    /// given, pasted or address; a webhook only, given when absent
    pub proof: Option<String>,
    pub check: Option<HookCheck>,
}

impl ListenerIn {
    pub fn rule(&self) -> Rule<'_> {
        Rule {
            name: &self.name,
            source: &self.source,
            target: self.target.as_deref(),
            every_min: self.every_min,
            field: self.field.as_deref(),
            field_values: self.field_values.as_ref().map(|values| serde_json::json!(values).to_string()),
            effect: &self.effect,
            effect_text: &self.effect_text,
            with_text: self.with_text,
            proof: self.proof.as_deref(),
            check_header: self.check.as_ref().map(|c| c.header.as_str()),
            check_text: self.check.as_ref().and_then(|c| c.text.as_deref()),
            check_kind: self.check.as_ref().map(|c| c.kind.as_str()),
        }
    }
}

fn wrong(field: &str, why: &str) -> ServiceError {
    ServiceError::BadRequest(format!("{field}: {why}"))
}

fn words(field: &str, text: &str, max: usize) -> ServiceResult<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(wrong(field, shown!("is empty")));
    }
    if text.chars().count() > max {
        return Err(wrong(field, &format!("is over {max} characters")));
    }
    Ok(text.to_string())
}

async fn watched_file(state: &AppState, path: &str) -> ServiceResult<()> {
    if !Path::new(path).is_absolute() {
        return Err(wrong("target", shown!("give the whole path of the file")));
    }
    if Path::new(path).is_dir() {
        return Err(wrong("target", shown!("is a folder, not a file")));
    }
    let private = redact::live_paths(state).await;
    if crate::platform::spellings(Path::new(path)).iter().any(|at| redact::hits(&at.to_string_lossy(), &private)) {
        return Err(wrong("target", shown!("is in a private path")));
    }
    Ok(())
}

async fn target_of(state: &AppState, source: &str, target: Option<&str>) -> ServiceResult<Option<String>> {
    match (source, target.map(str::trim).filter(|t| !t.is_empty())) {
        ("webhook", None) => Ok(None),
        ("webhook", Some(_)) => Err(wrong("target", shown!("a webhook has none"))),
        (_, None) => Err(wrong("target", shown!("is empty"))),
        ("file", Some(path)) => watched_file(state, path).await.map(|()| Some(path.to_string())),
        (_, Some(command)) => Ok(Some(command.to_string())),
    }
}

fn condition_of(source: &str, field: Option<&str>, values: Option<&[String]>) -> ServiceResult<(Option<String>, Option<Vec<String>>)> {
    if field.is_none() && values.is_none() {
        return Ok((None, None));
    }
    if source != "webhook" {
        return Err(wrong("field", shown!("only a webhook has a condition")));
    }
    let field = field.map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| wrong("field", shown!("name the field of these values")))?;
    let values: Vec<String> = values.unwrap_or_default().iter().map(|v| v.trim().to_string()).collect();
    if values.is_empty() || values.iter().any(String::is_empty) {
        return Err(wrong("field_values", shown!("give the values, none empty")));
    }
    Ok((Some(field.to_string()), Some(values)))
}

fn signed_text(kind: &str, text: Option<&str>) -> ServiceResult<Option<String>> {
    let fits = |t: &str| t.contains("{body}") && t.chars().count() <= SIGNED_MAX;
    match text {
        None if kind == "plain" => Ok(None),
        Some(_) if kind == "plain" => Err(wrong("check.text", shown!("nothing is signed when the header holds the secret"))),
        Some(text) if fits(text) => Ok(Some(text.to_string())),
        _ => Err(wrong("check.text", &format!("the signed text, with {{body}}, {SIGNED_MAX} characters at most"))),
    }
}

fn check_of(check: &HookCheck) -> ServiceResult<HookCheck> {
    let header = check.header.trim();
    if header.len() > HEADER_MAX || HeaderName::from_bytes(header.as_bytes()).is_err() {
        return Err(wrong("check.header", &format!("the name of a header, {HEADER_MAX} characters at most")));
    }
    if !matches!(check.kind.as_str(), "plain" | "sha256" | "sha1" | "sha512" | "ed25519") {
        return Err(wrong("check.kind", shown!("plain, sha256, sha1, sha512 or ed25519")));
    }
    let text = signed_text(&check.kind, check.text.as_deref())?;
    Ok(HookCheck { header: header.to_string(), kind: check.kind.clone(), text })
}

fn proof_of(input: &ListenerIn) -> ServiceResult<(Option<String>, Option<HookCheck>)> {
    if input.source != "webhook" {
        return match (&input.proof, &input.check) {
            (Some(_), _) => Err(wrong("proof", shown!("only a webhook has one"))),
            (_, Some(_)) => Err(wrong("check", shown!("only a webhook has one"))),
            _ => Ok((None, None)),
        };
    }
    let proof = input.proof.as_deref().unwrap_or("given");
    if !matches!(proof, "given" | "pasted" | "address") {
        return Err(wrong("proof", shown!("given, pasted or address")));
    }
    if proof == "address" && input.check.is_some() {
        return Err(wrong("check", shown!("the address is the proof")));
    }
    Ok((Some(proof.to_string()), input.check.as_ref().map(check_of).transpose()?))
}

/// The input as it is stored, or the field at fault.
pub async fn check(state: &AppState, input: &ListenerIn) -> ServiceResult<ListenerIn> {
    let name = words("name", &input.name, NAME_MAX)?;
    if name.chars().any(char::is_control) {
        return Err(wrong("name", shown!("one line, without control characters")));
    }
    let source = input.source.as_str();
    if !matches!(source, "webhook" | "command" | "file") {
        return Err(wrong("source", shown!("webhook, command or file")));
    }
    let target = target_of(state, source, input.target.as_deref()).await?;
    match (source, input.every_min) {
        ("command", Some(every)) if EVERY_MIN.contains(&every) => {}
        ("command", _) => return Err(wrong("every_min", shown!("1, 5, 15 or 60"))),
        (_, Some(_)) => return Err(wrong("every_min", shown!("only a command has one"))),
        (_, None) => {}
    }
    let (field, field_values) = condition_of(source, input.field.as_deref(), input.field_values.as_deref())?;
    if !matches!(input.effect.as_str(), "prompt" | "command") {
        return Err(wrong("effect", shown!("prompt or command")));
    }
    let effect_text = words("effect_text", &input.effect_text, EFFECT_MAX)?;
    let (proof, check) = proof_of(input)?;
    Ok(ListenerIn { name, target, field, field_values, effect_text, proof, check, ..input.clone() })
}

/// The address that leads to Nier from outside: HTTPS, without user, query or fragment.
pub fn outside_address(text: &str) -> ServiceResult<String> {
    let refused = || wrong("url", shown!("an https:// address without user, query or fragment"));
    let text = text.trim();
    if !text.starts_with("https://") || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(refused());
    }
    let url = reqwest::Url::parse(text).map_err(|_| refused())?;
    let plain = url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none();
    if !plain {
        return Err(refused());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}
