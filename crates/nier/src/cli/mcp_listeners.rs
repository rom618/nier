//! The listener tools.
use super::uclient::InternalCaller;
use serde_json::{Value, json};

pub const NAMES: [&str; 4] = ["listener_list", "listener_read", "listener_set", "listener_propose"];

const PROPOSE: &str = "Ask the user to add a listener to this conversation, or with id to change one (absent fields keep their value). Nier then does the waiting, with no tokens spent until there is a signal. The user sees one question and nothing starts before Accept; the answer comes as a message. source: webhook (any site or script calls an address of Nier), command (target, run every 1, 5, 15 or 60 minutes: a signal when its output is new) or file (target, whole path: a signal when it changes). effect: prompt (effect_text is sent to you) or command (effect_text is run at each signal, the signals in the JSON file named by NIER_SIGNAL_FILE). field and field_values: a webhook signals only when this field of its JSON or form body has one of these values. with_text: you read what is received; only the user ticks it for a webhook. proof and check: how a webhook's site proves itself, from the site's documentation (given: it takes a secret; pasted: it gives one; address: it only takes an address). The address and the secret of a webhook are for the user: you never see them.";

fn tool(name: &str, description: &str, properties: Value, required: &[&str], reads: bool) -> Value {
    let annotations = if reads { json!({"readOnlyHint": true, "openWorldHint": false}) } else { json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}) };
    json!({"name": name, "description": description, "inputSchema": {"type": "object", "properties": properties, "required": required}, "annotations": annotations})
}

pub fn tools() -> Vec<Value> {
    let text = json!({"type": "string"});
    let id = json!({"type": "integer"});
    let rule = json!({
        "id": id, "name": text, "source": {"type": "string", "enum": ["webhook", "command", "file"]}, "target": text,
        "every_min": {"type": "integer", "enum": [1, 5, 15, 60]}, "field": text, "field_values": {"type": "array", "items": text},
        "effect": {"type": "string", "enum": ["prompt", "command"]}, "effect_text": text, "with_text": {"type": "boolean"},
        "proof": {"type": "string", "enum": ["given", "pasted", "address"]},
        "check": {"type": "object", "properties": {"header": text, "kind": {"type": "string", "enum": ["plain", "sha256", "sha1", "sha512", "ed25519"]}, "text": text}, "required": ["header", "kind"]}
    });
    vec![
        tool(NAMES[0], "The listeners of this conversation: what each listens for, what it does, its status, the signals waiting and today's counts.", json!({}), &[], true),
        tool(NAMES[1], "The signals a listener keeps waiting, oldest first; those returned are not sent to you again. With signal: that one whole, unchanged. What is received is shown only where the user ticked it.", json!({"id": id, "signal": id}), &["id"], false),
        tool(NAMES[2], "Hold a listener (it keeps listening and keeps the signals until you read them or it is resumed), resume one you held, or stop one you proposed.", json!({"id": id, "to": {"type": "string", "enum": ["hold", "resume", "stop"]}}), &["id", "to"], false),
        tool(NAMES[3], PROPOSE, rule, &[], false),
    ]
}

pub fn added_to(mut list: Value) -> Value {
    if let Some(list) = list.as_array_mut() {
        list.extend(tools());
    }
    list
}

fn result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

pub async fn call(name: &str, args: &Value, caller: &dyn InternalCaller) -> Value {
    let route = name.trim_start_matches("listener_");
    let body = if args.is_object() { args.clone() } else { json!({}) };
    let answer = if name == NAMES[0] { caller.call("GET", "/internal/listeners/list", None).await } else { caller.call("POST", &format!("/internal/listeners/{route}"), Some(body)).await };
    match answer {
        Ok((200, v)) => result(v["text"].as_str().unwrap_or("").to_string(), false),
        Ok((status, v)) => result(v["error"].as_str().map_or_else(|| format!("not accepted ({status})"), str::to_string), true),
        Err(e) => result(format!("nier is not reachable: {e}"), true),
    }
}
