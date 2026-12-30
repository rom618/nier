//! The sub-agent tools, listed only where Nier offers them.
use super::uclient::{InternalCaller, encode_query};
use serde_json::{Value, json};

pub const NAMES: [&str; 5] = ["agent_models", "agent_start", "agent_wait", "agent_send", "agent_stop"];

const START: &str = "Start a sub-agent: another agent (Claude Code or Codex, any of their models) that does one task in the background and hands back its answer. The call returns right away. The result comes to you by itself when it ends: end your turn if you have nothing else to do. It sees nothing of this conversation, so task must say everything it needs. engine and model are required; agent_models lists them. access: read, work (writes only in the topic's folders) or full; without it, the highest this conversation can give. A Codex sub-agent below full cannot commit: commit yourself. Two agents must not write the same files. network is off unless asked. folder: where it works, default the topic folder. user_words: the person's own words agreeing to another family of models, when agent_models says to ask them first.";

fn tool(name: &str, description: &str, properties: Value, required: &[&str], reads: bool) -> Value {
    let annotations = if reads { json!({"readOnlyHint": true, "openWorldHint": false}) } else { json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}) };
    json!({"name": name, "description": description, "inputSchema": {"type": "object", "properties": properties, "required": required}, "annotations": annotations})
}

pub fn tools() -> Vec<Value> {
    let text = json!({"type": "string"});
    let id = json!({"type": "integer"});
    let start = json!({
        "title": {"type": "string", "description": "a few words the person reads"},
        "task": text, "engine": text, "model": text, "effort": text,
        "access": {"type": "string", "enum": ["read", "work", "full"]},
        "network": {"type": "boolean"}, "folder": text, "user_words": text
    });
    vec![
        tool(NAMES[0], "The engines, models, efforts, roles and access a sub-agent can have from this conversation, and the models to ask the person about first.", json!({"engine": text}), &[], true),
        tool(NAMES[1], START, start, &["title", "task", "engine", "model"], false),
        tool(NAMES[2], "The answers of finished sub-agents, and where the others stand. Waits until there is something new or the seconds have passed: up to 45; 0 answers right away. Without ids, every sub-agent of this conversation.", json!({"ids": {"type": "array", "items": id}, "seconds": id}), &[], true),
        tool(NAMES[3], "A message to a sub-agent at work, or a new turn for a finished one, which keeps what it has seen.", json!({"id": id, "text": text}), &["id", "text"], false),
        tool(NAMES[4], "Stop a sub-agent.", json!({"id": id}), &["id"], false),
    ]
}

/// The list of tools with these, where Nier offers them; Nier unreachable or refusing leaves it unchanged.
pub async fn added_to(mut list: Value, caller: &dyn InternalCaller) -> Value {
    let offered = matches!(caller.call("GET", "/internal/agents/offered", None).await, Ok((200, v)) if v["offered"] == true);
    if let Some(list) = list.as_array_mut().filter(|_| offered) {
        list.extend(tools());
    }
    list
}

fn result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

pub async fn call(name: &str, args: &Value, caller: &dyn InternalCaller) -> Value {
    let route = name.trim_start_matches("agent_");
    let answer = if name == NAMES[0] {
        let engine = args["engine"].as_str().map(|e| format!("?engine={}", encode_query(e))).unwrap_or_default();
        caller.call("GET", &format!("/internal/agents/{route}{engine}"), None).await
    } else {
        let body = if args.is_object() { args.clone() } else { json!({}) };
        caller.call("POST", &format!("/internal/agents/{route}"), Some(body)).await
    };
    match answer {
        Ok((200, v)) => result(v["text"].as_str().unwrap_or("").to_string(), false),
        Ok((status, v)) => result(v["error"].as_str().map_or_else(|| format!("not accepted ({status})"), str::to_string), true),
        Err(e) => result(format!("nier is not reachable: {e}"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_named_annotated_and_says_nothing_of_how_many() {
        let tools = tools();
        assert_eq!(tools.iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), NAMES);
        for tool in &tools {
            let name = tool["name"].as_str().unwrap();
            let reads = ["agent_models", "agent_wait"].contains(&name);
            assert_eq!(tool["annotations"]["readOnlyHint"], reads, "{name}");
            assert_eq!(tool["annotations"]["openWorldHint"], false, "{name}");
            let text = tool.to_string().to_lowercase();
            for word in ["limit", "at most", "at once"] {
                assert!(!text.contains(word), "{name}: {word}");
            }
        }
        for words in ["in the background", "end your turn", "cannot commit", "must not write the same files"] {
            assert!(tools[1]["description"].as_str().unwrap().contains(words), "{words}");
        }
    }
}
