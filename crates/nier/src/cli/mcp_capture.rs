//! The `capture` tool, listed only when Nier says captures are on.
use super::uclient::InternalCaller;
use serde_json::{Value, json};

pub const NAME: &str = "capture";

const DESCRIPTION: &str = "Take pictures of a web page in a browser run in a container, to check a screen you built or changed and to prove it: you get each picture to look at, and the path to name in your reply, where the user sees it. page: an http(s) address of this computer (localhost, *.localhost, 127.0.0.1, [::1]; start the server first) or an .html file of this topic in in/, out/, work/ or tmp/; only this computer can be reached: internet and network pages are refused, what the page asks elsewhere is refused and named in the answer, and a page that ends elsewhere gives no picture. name: letters, digits and -, 40 at most. To show a change, call with when \"before\" before you edit, then the same call with when \"after\". sizes: desktop (1440x900), phone (393x852, touch) or WIDTHxHEIGHT. themes: light, dark, as the system preference the page sees; a page that keeps its own choice needs a click step. steps run in order, again for each size and theme, 5 s each; an element is a CSS selector or text=Save and must match exactly one visible element. crop: take only that element and 16 px around. The browser has no profile and no cookies: a page that needs a sign-in shows its sign-in. Type a test account only, never a real password: steps stay in the conversation. A picture shows the page, not a desktop or phone app, and does not show that something works unless steps did it.";

pub fn tool() -> Value {
    let target = json!({"type": "string", "description": "CSS selector, or text=Save"});
    let step = |kind: &str| json!({"type": "object", "properties": {kind: target}, "required": [kind]});
    let typing = json!({"type": "object", "properties": {"type": target, "text": {"type": "string"}}, "required": ["type", "text"]});
    let press = json!({"type": "object", "properties": {"press": {"type": "string", "description": "Enter, Escape, Tab, ArrowDown… or one character"}}, "required": ["press"]});
    json!({
        "name": NAME,
        "description": DESCRIPTION,
        "inputSchema": {"type": "object", "properties": {
            "page": {"type": "string"},
            "name": {"type": "string"},
            "when": {"type": "string", "enum": ["before", "after"]},
            "sizes": {"type": "array", "items": {"type": "string"}, "description": "default [\"desktop\"]"},
            "themes": {"type": "array", "items": {"type": "string", "enum": ["light", "dark"]}, "description": "default [\"light\"]"},
            "steps": {"type": "array", "maxItems": 20, "items": {"anyOf": [step("click"), typing, press, step("scroll"), step("wait")]}},
            "crop": target
        }, "required": ["page", "name"]},
        "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
    })
}

/// The list of tools with this one, when captures are on.
pub async fn added_to(mut tools: Value, caller: &dyn InternalCaller) -> Value {
    let on = matches!(caller.call("GET", "/internal/capture", None).await, Ok((200, v)) if v["on"] == true);
    if let Some(list) = tools.as_array_mut().filter(|_| on) {
        list.push(tool());
    }
    tools
}

fn failed(text: String) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": true})
}

pub async fn call(args: &Value, caller: &dyn InternalCaller) -> Value {
    match caller.call("POST", "/internal/capture", Some(args.clone())).await {
        Ok((200, v)) => {
            let text = json!({"type": "text", "text": v["text"]});
            let images = v["images"].as_array().into_iter().flatten().map(|i| json!({"type": "image", "data": i["data"], "mimeType": i["mime"]}));
            json!({"content": std::iter::once(text).chain(images).collect::<Vec<_>>(), "isError": false})
        }
        Ok((status, v)) => failed(v["error"].as_str().map_or_else(|| format!("not accepted ({status})"), str::to_string)),
        Err(e) => failed(format!("nier is not reachable: {e}")),
    }
}
