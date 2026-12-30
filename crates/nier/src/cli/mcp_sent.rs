//! The `list_sent` tool, listed only when Nier says the conversation is Chat.
use super::uclient::InternalCaller;
use serde_json::{Value, json};

pub const NAME: &str = "list_sent";

pub(super) fn tool() -> Value {
    json!({
        "name": NAME,
        "description": "List what this conversation sent to topics through its route cards, newest first (the last 20): the topic, the first line of the message, when it was sent and where it stands now: working, waiting for you, finished with the first line of the topic's last answer, no answer yet, or not delivered. A private topic's line says nothing of what happened there.",
        "inputSchema": {"type": "object", "properties": {}},
        "annotations": {"readOnlyHint": true, "openWorldHint": false}
    })
}

pub async fn added_to(mut tools: Value, caller: &dyn InternalCaller) -> Value {
    let chat = matches!(caller.call("GET", "/internal/sent", None).await, Ok((200, _)));
    if let Some(list) = tools.as_array_mut().filter(|_| chat) {
        list.push(tool());
    }
    tools
}

pub async fn call(caller: &dyn InternalCaller) -> Value {
    let (text, failed) = match caller.call("GET", "/internal/sent", None).await {
        Ok((200, v)) => {
            let lines: Vec<&str> = v["sent"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            (if lines.is_empty() { "nothing sent by a route card".to_string() } else { lines.join("\n") }, false)
        }
        Ok((status, v)) => (v["error"].as_str().map_or_else(|| format!("listing failed ({status})"), str::to_string), true),
        Err(e) => (format!("nier is not reachable: {e}"), true),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": failed})
}
