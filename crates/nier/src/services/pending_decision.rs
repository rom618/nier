use crate::util::said::{Said, said, shown};
use crate::services::form_view;
use crate::services::message::with_also;
use crate::util::text::clip_chars;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct AnswerIn {
    pub allow: Option<bool>,
    pub choice: Option<String>,
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default)]
pub struct Decision {
    pub updated_permissions: Vec<Value>,
    pub allow: bool,
    pub message: Option<String>,
    pub updated_input: Option<Value>,
    pub interrupt: bool,
}

pub fn said(a: &AnswerIn) -> Option<&str> {
    a.text.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

pub fn form_decision(payload: &Value, a: &AnswerIn) -> Decision {
    let questions = payload.get("questions").cloned().unwrap_or(Value::Null);
    match &a.answers {
        Some(answers) if !answers.is_empty() => {
            let mut input = json!({"questions": questions, "answers": answers});
            // Claude Code prints a question's note, and drops an answer to a question it did not ask.
            if let Some(note) = said(a) && let Some(last) = form_questions(payload).into_iter().rfind(|q| answers.contains_key(*q)) {
                input["annotations"] = json!({last: {"notes": note}});
            }
            Decision { allow: true, updated_input: Some(input), ..Default::default() }
        }
        _ => Decision {
            allow: false,
            message: Some(match said(a) {
                Some(t) => format!("The user did not pick answers and wrote instead: {t}"),
                None => "The user declined to answer these questions.".into(),
            }),
            ..Default::default()
        },
    }
}

fn form_questions(payload: &Value) -> Vec<&str> {
    let list = payload.get("questions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter().map(|q| q.get("question").and_then(Value::as_str).unwrap_or("")).collect()
}

pub fn form_context(id: i64, payload: &Value) -> String {
    let numbered: Vec<String> = form_questions(payload).iter().enumerate().map(|(i, q)| format!("{}. {q}", i + 1)).collect();
    format!("Question #{id} was a form:\n{}", numbered.join("\n"))
}

pub fn form_answers_paste(id: i64, payload: &Value, a: &AnswerIn) -> (Option<String>, String) {
    let questions = form_questions(payload);
    let context = form_context(id, payload);
    match &a.answers {
        Some(m) if !m.is_empty() => {
            let given: Vec<String> = questions.iter().enumerate().filter_map(|(i, q)| m.get(*q).map(|v| format!("{}: {v}", i + 1))).collect();
            (Some(with_also(format!("Answers to question #{id}: {}", given.join("; ")), said(a))), context)
        }
        _ => (None, format!("{context}\nThe person did not pick answers: {}", a.text.as_deref().unwrap_or("declined"))),
    }
}

pub fn permission_decision(payload: &Value, a: &AnswerIn) -> Decision {
    let allow = allows(payload, a).unwrap_or(false);
    let refused = if form_view::is_plan(payload) { form_view::PLAN_KEEP_PLANNING } else { "The user refused in the Nier interface." };
    let message = (!allow).then(|| a.text.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| refused.into()));
    let updated_permissions = if allow && a.choice.as_deref() == Some(ALLOW_ALWAYS) { always_rules(payload) } else { Vec::new() };
    Decision { allow, message, updated_permissions, ..Default::default() }
}

pub fn allows(payload: &Value, a: &AnswerIn) -> Option<bool> {
    if form_view::is_plan(payload) { form_view::plan_allows(a.choice.as_deref()).or_else(|| permission_allow(a)) } else { permission_allow(a) }
}

pub const ALLOW_ALWAYS: &str = "allow_always";

pub fn permission_allow(a: &AnswerIn) -> Option<bool> {
    match a.choice.as_deref() {
        Some("allow") | Some(ALLOW_ALWAYS) => Some(true),
        Some("deny") => Some(false),
        _ => a.allow,
    }
}

fn rule_string(tool: &str, content: Option<&str>) -> String {
    match content.filter(|c| !c.is_empty()) {
        Some(c) => format!("{tool}({c})"),
        None => tool.to_string(),
    }
}

pub fn always_rules(payload: &Value) -> Vec<Value> {
    let suggested: Vec<Value> = payload.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
    if !suggested.is_empty() {
        return suggested
            .into_iter()
            .map(|mut s| {
                if s.is_object() {
                    s["destination"] = json!("session");
                }
                s
            })
            .collect();
    }
    let tool = payload.get("tool_name").and_then(Value::as_str);
    let command = payload.pointer("/tool_input/command").and_then(Value::as_str);
    match (tool, command) {
        (Some("Bash"), Some(c)) => vec![json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": c}], "behavior": "allow", "destination": "session"})],
        _ => Vec::new(),
    }
}

pub fn always_rule_strings(payload: &Value) -> Vec<String> {
    always_rules(payload)
        .iter()
        .filter(|s| s.get("type").and_then(Value::as_str) == Some("addRules") && s.get("behavior").and_then(Value::as_str).is_none_or(|b| b == "allow"))
        .flat_map(|s| s.get("rules").and_then(Value::as_array).cloned().unwrap_or_default())
        .filter_map(|r| Some(rule_string(r.get("toolName").and_then(Value::as_str)?, r.get("ruleContent").and_then(Value::as_str))))
        .collect()
}

pub fn always_label(payload: &Value) -> String {
    always_said(payload).text
}

pub fn always_said(payload: &Value) -> Said {
    let rules = always_rule_strings(payload);
    if let Some(domain) = rules.iter().find_map(|r| r.strip_prefix("WebFetch(domain:").and_then(|d| d.strip_suffix(')'))) {
        return said!("Allow always for the domain {domain}", domain = domain);
    }
    if !rules.is_empty() {
        return clipped(said!("Allow always: {rules}", rules = rules.join(", ")));
    }
    let suggested = payload.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
    let dirs: Vec<&str> = suggested
        .iter()
        .filter(|s| s.get("type").and_then(Value::as_str) == Some("addDirectories"))
        .flat_map(|s| s.get("directories").and_then(Value::as_array).into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    match suggested.iter().find(|s| s.get("type").and_then(Value::as_str) == Some("setMode")).and_then(|s| s.get("mode").and_then(Value::as_str)) {
        Some("acceptEdits") if !dirs.is_empty() => clipped(said!("Allow always: edits in {dirs} for this session", dirs = dirs.join(", "))),
        Some("acceptEdits") => Said::fixed(shown!("Allow always: edits for this session")),
        Some(mode) => clipped(said!("Allow always: mode {mode} for this session", mode = mode)),
        None => Said::fixed(shown!("Allow always: no rule to remember, same as Allow")),
    }
}

fn clipped(mut said: Said) -> Said {
    said.text = clip_chars(&said.text, 70);
    said
}

pub fn decision_json(d: &Decision) -> Value {
    let mut v = json!({"allow": d.allow});
    if let Some(m) = &d.message {
        v["message"] = json!(m);
    }
    if !d.updated_permissions.is_empty() {
        v["updated_permissions"] = json!(d.updated_permissions);
    }
    if let Some(i) = &d.updated_input {
        v["updated_input"] = i.clone();
    }
    if d.interrupt {
        v["interrupt"] = json!(true);
    }
    v
}

pub const TAKEOVER_DENY: &str = "The person wrote a message instead of answering this form. Read it next, before anything else; ask again only if it still applies.";
pub const TAKEOVER_UNSEEN: &str = "The person never saw this form: it was still hidden while they typed the message that follows. Read that message first, and ask again if it still applies.";
pub const TAKEOVER_INTERRUPT: bool = true;

pub fn takeover_decision(seen: bool) -> Decision {
    let why = if seen { TAKEOVER_DENY } else { TAKEOVER_UNSEEN };
    Decision { allow: false, message: Some(why.into()), interrupt: TAKEOVER_INTERRUPT, ..Default::default() }
}
