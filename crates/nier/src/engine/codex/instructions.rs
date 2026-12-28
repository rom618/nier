//! The developer instructions of a Codex worker: the person's own, then Nier's rules.
use super::app::CodexConfig;
use crate::engine::profile::probe;
use crate::engine::{EngineError, EngineResult, WorkerSpec};
use serde_json::{Value, json};

const OPEN: &str = "<nier_rules>";

/// `developerInstructions` takes the place of the person's `developer_instructions`, so theirs is sent along with Nier's.
pub async fn of(cfg: &CodexConfig, spec: &WorkerSpec) -> EngineResult<Option<String>> {
    let Some(rules) = &spec.rules else { return Ok(None) };
    let own = probe::codex_instructions(&cfg.codex_bin, &spec.cwd, cfg.ready_wait).await.map_err(|e| EngineError::Failed(format!("codex config/read: {e}")))?;
    let rules = format!("{OPEN}\n{rules}\n</nier_rules>");
    Ok(Some(match own.filter(|text| !text.trim().is_empty()) {
        Some(own) => format!("{own}\n\n{rules}"),
        None => rules,
    }))
}

pub fn item(text: &str) -> Value {
    json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": text}]})
}

/// Whether the latest Nier rules of this history are exactly `text`: a resumed thread keeps what it was given and ignores `developerInstructions`.
pub fn holds(history: &str, text: &str) -> bool {
    history.lines().rev().filter(|line| line.contains(OPEN)).find_map(latest).is_some_and(|latest| latest == text)
}

fn latest(line: &str) -> Option<String> {
    let line: Value = serde_json::from_str(line).ok()?;
    let items = match line["type"].as_str()? {
        "response_item" => std::slice::from_ref(&line["payload"]),
        "compacted" => line["payload"]["replacement_history"].as_array()?.as_slice(),
        _ => return None,
    };
    let developer = items.iter().filter(|item| item["role"] == "developer");
    let mut texts = developer.flat_map(|item| item["content"].as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()));
    texts.rfind(|text| text.contains(OPEN)).map(String::from)
}
