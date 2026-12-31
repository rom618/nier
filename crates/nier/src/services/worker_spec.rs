use crate::util::said::{Said, said, shown};
use crate::AppState;
use crate::config::Config;
use crate::db::topics as q;
use crate::engine::profile_of;
use crate::error::{ServiceError, ServiceResult};

pub fn claude_mode(mode: &str) -> &str {
    match mode {
        "accept edits" => "acceptEdits",
        other => other,
    }
}

pub const AUTO_OFF_NOTICE: &str = shown!("Auto mode is off with the external permission judge: this agent runs in Default mode and the judge answers its tool permissions.");

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    None,
    AutoOff,
    Unchecked,
}

pub fn unchecked_notice(label: &str) -> String {
    unchecked_said(label).text
}

fn unchecked_said(label: &str) -> Said {
    said!("{label} runs in Auto: nothing checks its commands, neither Nier nor the permission judge.", label = label)
}

pub fn guarded_notice(label: &str) -> String {
    guarded_said(label).text
}

fn guarded_said(label: &str) -> Said {
    said!("{label} runs in Auto: it approves every action itself, and only the guard hook checks them.", label = label)
}

pub fn unchecked_text(state: &AppState, engine: &str) -> Said {
    let label = engine_label(engine);
    if profile_of(engine).is_some_and(|p| (p.guarded)(&state.config)) { guarded_said(label) } else { unchecked_said(label) }
}

pub fn worker_mode<'a>(state: &AppState, topic: &'a q::TopicRow, engine: &str) -> (&'a str, Notice) {
    if !state.engine.has(engine, "permission_modes") {
        return ("auto", Notice::Unchecked);
    }
    if topic.perm_mode == "auto" && state.config.permission_judge == crate::config::PermissionJudge::External {
        return ("default", Notice::AutoOff);
    }
    (claude_mode(&topic.perm_mode), Notice::None)
}

pub fn effective_model(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.model.clone().or_else(|| profile_of(&thread.engine).and_then(|p| (p.default_model)(&state.config)))
}

pub fn effective_effort(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.effort.clone().or_else(|| profile_of(&thread.engine).and_then(|p| (p.default_effort)(&state.config)))
}

pub fn engine_label(name: &str) -> &'static str {
    profile_of(name).map_or("unknown engine", |p| p.label)
}

/// The rules text given to every engine's worker, read at each start; `None` when no file is set or it is blank.
pub fn worker_rules(config: &Config) -> ServiceResult<Option<String>> {
    let Some(path) = &config.worker_append_prompt_file else { return Ok(None) };
    let body = std::fs::read_to_string(path).map_err(|e| ServiceError::Internal(format!("worker did not start: NIER_WORKER_APPEND_PROMPT_FILE {}: {e}", path.display())))?;
    let body = body.trim();
    Ok((!body.is_empty()).then(|| body.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_mapping() {
        assert_eq!(claude_mode("accept edits"), "acceptEdits");
        assert_eq!(claude_mode("plan"), "plan");
    }
}
