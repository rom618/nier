use axum::http::StatusCode;
use crate::util::said::said;
use crate::util::said::shown;
use crate::error::{ServiceError, ServiceResult};

/// One message for the agent: the person's own words first, as a plain line an external permission judge reads as theirs, then Nier's notes under the app label. Typed, never pasted, so it stays plain in the transcript.
pub fn message_parts(own: &str, answers: Option<&str>, notes: &[&str]) -> String {
    let person = match answers {
        Some(a) => format!("{own}\n\n{a}"),
        None => own.to_string(),
    };
    if notes.is_empty() {
        person
    } else {
        format!("{person}\n\n{}", crate::engine::from_app(&notes.join("\n\n")))
    }
}

pub fn validate_message(text: &str) -> ServiceResult<()> {
    if text.trim().is_empty() {
        return Err(ServiceError::BadRequest(shown!("text is empty").into()));
    }
    check_length(text)?;
    check_message(text)
}

pub fn check_length(text: &str) -> ServiceResult<()> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ServiceError::BadRequest(shown!("text is longer than 100000 bytes").into()));
    }
    Ok(())
}

/// The free text of the Review step, on its own line after the answers.
pub fn with_also(answers: String, also: Option<&str>) -> String {
    match also {
        Some(also) => format!("{answers}\nAlso: {also}"),
        None => answers,
    }
}

pub const MAX_MESSAGE_BYTES: usize = 100_000;

pub const NATIVE: &[(&str, &str, bool)] = &[
    ("compact", shown!("Summarize the conversation to free context"), false),
    ("clear", shown!("Start a fresh conversation"), false),
    ("status", shown!("Show engine, model and usage"), false),
    ("cost", shown!("Show points spent in this topic"), false),
    ("agents", shown!("Browse sub-agents and background tasks"), true),
    ("help", shown!("Show all shortcuts"), true),
    ("rewind", shown!("Go back to an earlier message"), true),
    ("resume", shown!("Resume an earlier conversation"), true),
    ("tasks", shown!("Show the agent's checklist"), true),
    ("roadmap", shown!("Show the road map of the tasks"), true),
    ("context", shown!("Show how full the context is"), true),
    ("permissions", shown!("Set the permission mode: default, accept edits, plan, auto"), true),
    ("btw", shown!("Ask a side question without adding it to the conversation"), true),
    ("model", shown!("Choose the model: opus, sonnet, haiku, fable, default"), true),
    ("effort", shown!("Choose the effort: low, medium, high, xhigh, max, default"), true),
    ("auto-items", shown!("Turn into items the questions and to-dos left in replies of this topic: on, off"), false),
];

pub const BLOCKED: &[&str] = &[
    "config",
    "settings",
    "memory",
    "hooks",
    "mcp",
    "login",
    "logout",
    "doctor",
    "theme",
    "ide",
    "export",
    "plugin",
    "plugins",
    "statusline",
    "terminal-setup",
    "vim",
    "upgrade",
    "add-dir",
    "output-style",
    "privacy-settings",
    "keybindings",
    "exit",
    "quit",
    "bashes",
    "todos",
];

pub fn parse(text: &str) -> Option<(String, String)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ':' | '_' | '-'))).unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let (name, tail) = rest.split_at(end);
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some((name.to_string(), tail.trim().to_string()))
}

pub fn is_native(name: &str) -> bool {
    NATIVE.iter().any(|(n, _, _)| *n == name)
}

pub fn is_blocked(name: &str) -> bool {
    BLOCKED.contains(&name)
}

pub fn check_message(text: &str) -> ServiceResult<()> {
    let Some((name, _)) = parse(text) else { return Ok(()) };
    if is_native(&name) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("/{name} is a Nier command", name = name)));
    }
    if is_blocked(&name) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("/{name} is not available in Nier: it opens a Claude Code dialog Nier cannot show", name = name)));
    }
    Ok(())
}

pub use crate::services::model::event::Origin;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::APP_LABEL;

    #[test]
    fn the_persons_words_come_first_then_nier_notes_under_the_label_in_one_message() {
        assert_eq!(message_parts("go on", None, &[]), "go on");
        let sent = message_parts("Answer to question #4: Yes", Some("My answers in Nier:\n- Item #2: Done"), &["Question #4 was: \"Delete it?\"", "The items the person's answers refer to:\n- Item #2"]);
        assert_eq!(sent, format!("Answer to question #4: Yes\n\nMy answers in Nier:\n- Item #2: Done\n\n{APP_LABEL}\nQuestion #4 was: \"Delete it?\"\n\nThe items the person's answers refer to:\n- Item #2"));
        assert!(crate::engine::claude_code::adapter::typed(&sent));
    }
}
