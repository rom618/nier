//! What a webhook's body is: its kind, the fields a condition reads and the line a signal shows.
use serde_json::Value;

pub enum Content {
    Empty,
    Binary,
    Json(Value),
    Form(Vec<(String, String)>),
    Xml,
    Multipart,
    Text,
}

impl Content {
    fn name(&self) -> &'static str {
        match self {
            Content::Empty => "empty",
            Content::Binary => "binary",
            Content::Json(_) => "JSON",
            Content::Form(_) => "form",
            Content::Xml => "XML",
            Content::Multipart => "multipart",
            Content::Text => "text",
        }
    }

    /// The kind and the size: nothing the caller wrote.
    pub fn summary(&self, len: usize) -> String {
        match self {
            Content::Empty => "empty".into(),
            _ => format!("{}, {}", self.name(), super::size_text(len as u64)),
        }
    }

    /// What the agent can read, when the listener gives the text.
    pub fn text(&self, body: &[u8]) -> String {
        match self {
            Content::Empty | Content::Binary => self.summary(body.len()),
            _ => String::from_utf8_lossy(body).into_owned(),
        }
    }

    /// `field = value` when the field has one of the values, else why there is no signal.
    pub fn matched(&self, field: &str, values: &[String]) -> Result<String, String> {
        let found = match self {
            Content::Json(json) => walk(json, field),
            Content::Form(pairs) => form_field(pairs, field),
            _ => return Err(format!("No signal: this body ({}) has no fields to look at", self.name())),
        };
        match found {
            None => Err(format!("No signal: {field} is absent")),
            Some(value) if values.contains(&value) => Ok(format!("{field} = {value}")),
            Some(_) => Err(format!("No signal: {field} is not one of the values")),
        }
    }
}

pub fn read(content_type: &str, body: &[u8]) -> Content {
    if body.is_empty() {
        return Content::Empty;
    }
    let Ok(text) = std::str::from_utf8(body) else { return Content::Binary };
    let kind = content_type.to_ascii_lowercase();
    if kind.starts_with("multipart/") {
        return Content::Multipart;
    }
    if let Ok(json) = serde_json::from_str::<Value>(text)
        && (kind.contains("json") || json.is_object() || json.is_array())
    {
        return Content::Json(json);
    }
    if kind.starts_with("application/x-www-form-urlencoded") {
        Content::Form(pairs(text))
    } else if kind.contains("xml") || text.trim_start().starts_with("<?xml") {
        Content::Xml
    } else {
        Content::Text
    }
}

/// The names and values of a form or a query.
pub fn pairs(encoded: &str) -> Vec<(String, String)> {
    let Ok(mut url) = reqwest::Url::parse("http://form.invalid/") else { return Vec::new() };
    url.set_query(Some(encoded));
    url.query_pairs().into_owned().collect()
}

/// A dotted path through objects and lists, to a text, a number or a yes or no.
fn walk(json: &Value, path: &str) -> Option<String> {
    let found = path.split('.').try_fold(json, |at, key| match at {
        Value::Array(list) => list.get(key.parse::<usize>().ok()?),
        _ => at.get(key),
    })?;
    match found {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(yes) => Some(yes.to_string()),
        _ => None,
    }
}

/// The field of that name, else `name.path` into a field that holds JSON.
fn form_field(pairs: &[(String, String)], field: &str) -> Option<String> {
    let value = |name: &str| pairs.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    if let Some(found) = value(field) {
        return Some(found.clone());
    }
    let (name, path) = field.split_once('.')?;
    walk(&serde_json::from_str(value(name)?).ok()?, path)
}
