use super::{mcp_agents, mcp_capture, mcp_listeners, mcp_sent};
use super::uclient::{InternalCaller, encode_query};
use crate::services::network::Address;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

fn task_tools() -> [Value; 3] {
    let ids = json!({"type": "array", "items": {"type": "integer"}, "description": "ids of the tasks, questions or scripts this comes after; [] when nothing blocks it"});
    let date = json!({"type": ["string", "null"], "description": "not before this date: YYYY-MM-DD, YYYY-MM-DD HH:MM local, or RFC 3339; null clears"});
    let note = json!({"type": "string", "description": "where it stands: branch, what it waits for, what is left"});
    let progress = json!({"type": "integer", "minimum": 0, "maximum": 5});
    [
        json!({
            "name": "task_add",
            "description": "Add a task to this topic's list, which the user sees with its road map. text: the request in the user's words. after is required. state: todo (default) or run.",
            "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}, "after": ids, "from": date, "state": {"type": "string", "enum": ["todo", "run"]}, "note": note, "progress": progress}, "required": ["text", "after"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false},
            "_meta": {"anthropic/alwaysLoad": true}
        }),
        json!({
            "name": "task_set",
            "description": "Change a task of this topic: state run when you start it, done once it is done and verified, dropped when the user cancels it (say why in note). after replaces what it comes after (finished ones stay). Refused with the fix when the order does not allow it; finishing answers which tasks can start now.",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}, "state": {"type": "string", "enum": ["todo", "run", "done", "dropped"]}, "after": ids, "from": date, "note": note, "progress": progress, "text": {"type": "string"}}, "required": ["id"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false},
            "_meta": {"anthropic/alwaysLoad": true}
        }),
        json!({
            "name": "task_list",
            "description": "The open tasks of this topic with their id, state (locked, ready, run), what they come after and their date.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
            "_meta": {"anthropic/alwaysLoad": true}
        }),
    ]
}

pub fn tools() -> Value {
    let mut tools = fixed_tools();
    if let Some(list) = tools.as_array_mut() {
        list.extend(task_tools());
    }
    tools
}

fn fixed_tools() -> Value {
    json!([
        {
            "name": "signal",
            "description": "Press a Nier interface button so the user's screen shows your state. verb: status, done, question, blocked, problem, and the other registered verbs. text: one short line for the user. To ask the user questions with options while other work can go on (sub-agents running, steps left), use verb question with data {questions: [{question, header, options: [{label, description?, preview?}], multiSelect?}]}, 1 to 4 questions of 2 to 4 options each: the user gets the same form, the call returns at once, you go on, and the answer arrives later as a message. Do not act on an assumed answer, and say in your reply which work waits for it. Use AskUserQuestion only when nothing can be done without the answer. What waits for the user lives as an item (question, run-script): never restate open items in your replies, at most one line \"N open items\"; close an item of this topic with item-done as soon as it is done, even one another thread or an earlier session created (it cannot close imported TODO lines still open in their file, items of another topic or a question the user created); use item-done with the reason for a question or check of yours that became obsolete: it is withdrawn, and nothing changes if the user already answered. Withdraw the same way a script item you no longer need that never ran, and keep a script's file while its item is open (a script that ran is closed by the user, not by you). todo-for-you is only for a step the user asked to be reminded of, or put off with nothing else left to do: by default work with a step only they can do stays yours, you do the rest and ask for that step in the chat while they are there. Your own next steps (to test, to finish, to propose) are tasks (task_add, or todo-for-me), shown with the topic's tasks and not in the user's Later list. A task that must wait gets from (a date) or after (ids) in task_add and task_set, or data.not_before and data.after_item in todo-for-me and todo-wait: Nier marks it due and starts you when that comes. Without one, nothing brings it back. propose-split data: {parts: [{name, goal?, threads?: [ids of this topic's threads that move whole], range?: {thread_id, from_event, to_event?}}]}, a range moves the messages of one thread from that event id to to_event or to the end into a new thread of the part. propose-kind data: {kind: area or task, topic?: id or exact name of another topic (topic_list), default this topic}; the card names the target topic and nothing changes before the user accepts. The task list is kept with the tools task_add, task_set and task_list; the verbs task-add (text; data {status?, progress?, note?}) and task-update (data {id, status?, progress?, note?, text?}) still work. open-topic gives the user a button to another topic: data {topic: id or exact name, thread?, event?: the # number of search_all}.",
            "inputSchema": {"type": "object", "properties": {"verb": {"type": "string"}, "text": {"type": "string"}, "data": {"type": "object"}}, "required": ["verb", "text"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "history_search",
            "description": "Search the earlier conversation of this topic. Returns the matching messages in time order, each as #<event id> (seq <seq>, <UTC time>, <kind>) followed by its full text (clipped at 2000 characters and ending in ... when longer). Quote from it directly. Use history_event with the event id to read one message in full (up to 8000 characters).",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["query"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "history_event",
            "description": "Read one message of this topic's conversation in full (up to 8000 characters) by the event id that history_search printed after the #. From Chat, also one of another topic, by the id search_all printed, unless that topic is private. Without an id: the last 5 answers of a topic (topic: id or name, this one when none).",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}, "topic": {"type": ["string", "integer"]}}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "topic_items",
            "description": "List the open later and check items of this topic (id, kind, text; \"yours\" marks your own to-dos, the others are the user's). Close one, whichever thread or session created it, once finished, with signal verb item-done, data {\"id\": <id>}. Do not restate them in your replies: at most one line \"N open items\".",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "topic_list",
            "description": "List the user's active topics (id, name, slot, kind, where it stands now, goal, or recent thread titles when it has no goal) so you can find the one a request names, by name or by its slot number. Used in the Chat conversation with signal verb propose-route; from a topic, talk to another topic with message_topic.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "message_topic",
            "description": "Send a message to the agent of another topic, now: \"tell the <name> topic\", \"ask the session in slot N\", \"send it to slot N\". Give topic (id or exact name, from topic_list) or slot (1 to 20), optionally thread (an id of that topic; default its most recently active open thread), and text. The message lands in that conversation at once (the person sees it there, marked as from you), its agent is started if asleep and reads it, and it can answer you the same way. Answers arrive as a new message in your conversation. Do not answer a plain acknowledgement; 10 agent messages per thread per 10 minutes at most. Use a later item there (nier skill, items.add, owner agent) only for work that should wait until that topic next runs on its own. Refused from Chat, which uses signal verb propose-route.",
            "inputSchema": {"type": "object", "properties": {"topic": {"type": ["string", "integer"]}, "slot": {"type": "integer"}, "thread": {"type": "integer"}, "text": {"type": "string"}}, "required": ["text"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "search_all",
            "description": "Search every topic's conversations at once (private topics excepted) when you do not know which topic holds something: \"where is the conversation about X\". Each word matches as a word prefix. Returns topics whose name and goal hold every word, then sessions whose title or first messages hold them, then matching messages by relevance then date, one per line: topic › thread, UTC date, [archived] when archived, the snippet with matched words in brackets, and #<event id>. After finding the place, answer in one line and press signal verb open-topic with data {topic, event or thread} so the user gets a button to go there; history_event only reads messages of this topic.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["query"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }
    ])
}

fn hit_text(h: &Value) -> String {
    format!("#{} (seq {}, {}, {})\n{}", h["event_id"], h["seq"], h["when"].as_str().unwrap_or(""), h["kind"].as_str().unwrap_or(""), h["text"].as_str().unwrap_or(""))
}

fn all_hit_text(h: &Value) -> String {
    let place = match h["thread_title"].as_str() {
        Some(t) => format!("{} › {}", h["topic_name"].as_str().unwrap_or(""), t),
        None => format!("topic {}", h["topic_name"].as_str().unwrap_or("")),
    };
    let when = h["ts"].as_i64().map(crate::services::conversation::format_utc).unwrap_or_default();
    let archived = if h["archived"] == true { " [archived]" } else { "" };
    let what = match h["kind"].as_str().unwrap_or("") {
        "message" => format!("#{} topic id {}", h["event_id"], h["topic_id"]),
        "session" => format!("session {} topic id {}", h["transcript_id"], h["topic_id"]),
        _ => format!("topic id {}", h["topic_id"]),
    };
    format!("{place} ({when}){archived} {what}: {}", h["snippet"].as_str().unwrap_or("").replace('\n', " "))
}

fn topic_line(t: &Value) -> String {
    let slot = t["slot"].as_i64().map(|s| format!(" (slot {s})")).unwrap_or_default();
    let state = t["state"].as_str().map(|s| format!(", {s}")).unwrap_or_default();
    let goal = t["goal"].as_str().filter(|g| !g.is_empty()).map(|g| format!(": {g}")).unwrap_or_default();
    let titles: Vec<&str> = t["threads"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    format!("#{} {}{slot} [{}{state}]{goal}{}", t["id"], t["name"].as_str().unwrap_or(""), t["kind"].as_str().unwrap_or(""), crate::services::bootstrap::thread_list(&titles))
}

fn signal_reply(v: &Value) -> String {
    if let Some(n) = v.get("task_id").and_then(Value::as_i64) {
        return format!("task #{n}");
    }
    if let (Some(question), Some(item)) = (v.get("pending_id").and_then(Value::as_i64), v.get("item_id").and_then(Value::as_i64)) {
        return format!("shown to the user; the answer arrives as a message about question #{question}; item-done with data.id {item} withdraws it");
    }
    match (v.get("item_id").and_then(Value::as_i64), v.get("wait").and_then(Value::as_str)) {
        (Some(id), Some(wait)) => format!("shown to the user; item #{id}: {wait}"),
        _ => "shown to the user".into(),
    }
}

fn text_result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

async fn task_call(name: &str, args: &Value, caller: &dyn InternalCaller) -> Value {
    let (method, path, body) = match name {
        "task_add" => ("POST", "/internal/task/add", Some(args.clone())),
        "task_set" => ("POST", "/internal/task/set", Some(args.clone())),
        "task_list" => ("GET", "/internal/tasks", None),
        other => return text_result(format!("unknown tool {other}"), true),
    };
    match caller.call(method, path, body).await {
        Ok((200, v)) => text_result(v["text"].as_str().unwrap_or("").to_string(), false),
        Ok((status, v)) => text_result(format!("not accepted ({status}): {}", v.get("error").and_then(Value::as_str).unwrap_or("")), true),
        Err(e) => text_result(format!("nier is not reachable: {e}"), true),
    }
}

async fn history_event(args: &Value, caller: &dyn InternalCaller) -> Value {
    let id = args.get("id").and_then(Value::as_i64);
    let path = match (id, args.get("topic").filter(|t| !t.is_null())) {
        (Some(id), _) => format!("/internal/history/event?id={id}"),
        (None, Some(topic)) => format!("/internal/history/event?topic={}", encode_query(&topic.as_str().map_or_else(|| topic.to_string(), str::to_string))),
        (None, None) => "/internal/history/event".into(),
    };
    match caller.call("GET", &path, None).await {
        Ok((200, v)) if id.is_some() => text_result(hit_text(&v["event"]), false),
        Ok((200, v)) => {
            let answers: Vec<String> = v["events"].as_array().into_iter().flatten().map(hit_text).collect();
            text_result(if answers.is_empty() { "no answer in that topic yet".into() } else { answers.join("\n\n") }, false)
        }
        Ok((404, _)) => text_result("no such message that this conversation may read".into(), true),
        Ok((status, _)) => text_result(format!("read failed ({status})"), true),
        Err(e) => text_result(format!("nier is not reachable: {e}"), true),
    }
}

pub async fn call_tool(name: &str, args: &Value, caller: &dyn InternalCaller) -> Value {
    match name {
        "signal" => {
            let body = json!({"verb": args.get("verb"), "text": args.get("text"), "data": args.get("data")});
            match caller.call("POST", "/internal/button", Some(body)).await {
                Ok((200, v)) => text_result(signal_reply(&v), false),
                Ok((status, v)) => text_result(format!("not accepted ({status}): {}", v.get("error").and_then(Value::as_str).unwrap_or("")), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "history_search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let mut path = format!("/internal/history?q={}", encode_query(query));
            if let Some(limit) = args.get("limit").and_then(Value::as_i64) {
                path.push_str(&format!("&limit={limit}"));
            }
            match caller.call("GET", &path, None).await {
                Ok((200, v)) => {
                    let lines: Vec<String> = v["hits"].as_array().map(|hits| hits.iter().map(hit_text).collect()).unwrap_or_default();
                    text_result(if lines.is_empty() { "no matches".into() } else { lines.join("\n\n") }, false)
                }
                Ok((status, _)) => text_result(format!("search failed ({status})"), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "search_all" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let mut path = format!("/internal/search-all?q={}", encode_query(query));
            if let Some(limit) = args.get("limit").and_then(Value::as_i64) {
                path.push_str(&format!("&limit={limit}"));
            }
            match caller.call("GET", &path, None).await {
                Ok((200, v)) => {
                    let lines: Vec<String> = v["hits"].as_array().map(|hits| hits.iter().map(all_hit_text).collect()).unwrap_or_default();
                    text_result(if lines.is_empty() { "no matches".into() } else { lines.join("\n") }, false)
                }
                Ok((status, _)) => text_result(format!("search failed ({status})"), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "history_event" => history_event(args, caller).await,
        "topic_items" => match caller.call("GET", "/internal/items", None).await {
            Ok((200, v)) => {
                let lines: Vec<String> = v["items"].as_array().map(|items| items.iter().map(|i| format!("#{} [{}{}{}] {}", i["id"], i["kind"].as_str().unwrap_or(""), if i["owner"] == "agent" { ", yours" } else { "" }, i["wait"].as_str().map(|w| format!(", {w}")).unwrap_or_default(), i["text"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                text_result(if lines.is_empty() { "no open items".into() } else { lines.join("\n") }, false)
            }
            Ok((status, _)) => text_result(format!("listing failed ({status})"), true),
            Err(e) => text_result(format!("nier is not reachable: {e}"), true),
        },
        "topic_list" => match caller.call("GET", "/internal/topics", None).await {
            Ok((200, v)) => {
                let lines: Vec<String> = v["topics"]
                    .as_array()
                    .map(|ts| ts.iter().map(topic_line).collect())
                    .unwrap_or_default();
                text_result(if lines.is_empty() { "no topics".into() } else { lines.join("\n") }, false)
            }
            Ok((status, _)) => text_result(format!("listing failed ({status})"), true),
            Err(e) => text_result(format!("nier is not reachable: {e}"), true),
        },
        "message_topic" => {
            let body = json!({"topic": args.get("topic"), "slot": args.get("slot"), "thread": args.get("thread"), "text": args.get("text").and_then(Value::as_str).unwrap_or("")});
            match caller.call("POST", "/internal/message", Some(body)).await {
                Ok((200, v)) => text_result(
                    format!("sent to {} > {} (topic {}, thread {}, message #{}); its agent reads it now, and an answer comes back here as a message", v["topic_name"].as_str().unwrap_or(""), v["thread_title"].as_str().unwrap_or(""), v["topic_id"], v["thread_id"], v["event_id"]),
                    false,
                ),
                Ok((status, v)) => text_result(format!("not sent ({status}): {}", v.get("error").and_then(Value::as_str).unwrap_or("")), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        other => task_call(other, args, caller).await,
    }
}

pub async fn handle(msg: &Value, caller: &dyn InternalCaller) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let reply = |result: Value| id.clone().map(|id| json!({"jsonrpc": "2.0", "id": id, "result": result}));
    match method {
        "initialize" => reply(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "nier", "version": env!("CARGO_PKG_VERSION")}
        })),
        "tools/list" => reply(json!({"tools": mcp_sent::added_to(mcp_agents::added_to(mcp_capture::added_to(mcp_listeners::added_to(tools()), caller).await, caller).await, caller).await})),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(Value::Null);
            reply(match name {
                mcp_capture::NAME => mcp_capture::call(&args, caller).await,
                mcp_sent::NAME => mcp_sent::call(caller).await,
                agent if mcp_agents::NAMES.contains(&agent) => mcp_agents::call(agent, &args, caller).await,
                listener if mcp_listeners::NAMES.contains(&listener) => mcp_listeners::call(listener, &args, caller).await,
                other => call_tool(other, &args, caller).await,
            })
        }
        _ => id.map(|id| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown method"}})),
    }
}

const PUBLIC_API: &str = "https://api.anthropic.com";
const ROUTED_ELSEWHERE: [&str; 8] = ["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY", "ANTHROPIC_UNIX_SOCKET", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];

/// The host and port the Claude Code that started this server sends its requests to; `None` when a cloud provider, a proxy or a socket decides it.
fn api_address(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    if ROUTED_ELSEWHERE.iter().any(|name| set(name).is_some()) {
        return None;
    }
    Address::of(&set("ANTHROPIC_BASE_URL").unwrap_or_else(|| PUBLIC_API.into())).map(|a| a.to_line())
}

/// Claude Code hands its MCP servers the environment its own settings give it: what it really uses, never read from a settings file.
pub async fn report_api_address(env: impl Fn(&str) -> Option<String>, caller: &dyn InternalCaller) {
    if let Some(address) = api_address(env) {
        let _ = caller.call("POST", "/internal/api-address", Some(json!({"address": address}))).await;
    }
}

pub async fn serve<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(reader: R, mut writer: W, caller: &dyn InternalCaller) -> std::io::Result<()> {
    let mut lines = reader.lines();
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(out) = handle(&msg, caller).await {
            writer.write_all(format!("{out}\n").as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_the_one_the_engine_uses_without_its_key_or_unknown() {
        let of = |vars: &[(&str, &str)]| api_address(|name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()));
        assert_eq!(of(&[]).as_deref(), Some("api.anthropic.com:443"));
        assert_eq!(of(&[("ANTHROPIC_BASE_URL", "")]).as_deref(), Some("api.anthropic.com:443"));
        assert_eq!(of(&[("ANTHROPIC_BASE_URL", concat!("http://name:secret", "@gate.invalid:8080/k/secret"))]).as_deref(), Some("gate.invalid:8080"));
        for routed in ROUTED_ELSEWHERE {
            assert_eq!(of(&[(routed, "1")]), None, "{routed}");
        }
    }

    #[test]
    fn the_signal_answer_names_a_task_number_or_says_shown() {
        assert_eq!(signal_reply(&json!({"shown": true, "task_id": 4})), "task #4");
        assert_eq!(signal_reply(&json!({"shown": true, "pending_id": 7, "item_id": 9})), "shown to the user; the answer arrives as a message about question #7; item-done with data.id 9 withdraws it");
        assert_eq!(signal_reply(&json!({"shown": true})), "shown to the user");
    }

    #[test]
    fn the_tool_notes_say_not_to_restate_open_items() {
        let tools = tools();
        let desc = |i: usize| tools[i]["description"].as_str().unwrap().to_string();
        assert!(desc(0).contains("never restate open items") && desc(0).contains("item-done"));
        assert!(desc(0).contains("another thread or an earlier session created") && desc(0).contains("cannot close imported TODO lines") && desc(0).contains("a script item you no longer need that never ran"));
        assert!(desc(0).contains("threads?: [ids") && desc(0).contains("range?: {thread_id, from_event, to_event?}"));
        assert!(desc(3).contains("at most one line"));
        assert!(desc(0).contains("todo-for-me") && desc(0).contains("not in the user's Later list") && desc(3).contains("\"yours\" marks your own to-dos"));
        assert!(desc(0).contains("propose-kind data: {kind: area or task, topic?: id or exact name of another topic"));
    }

    #[test]
    fn the_task_tools_are_always_loaded_and_adding_needs_after() {
        let tools = tools();
        for name in ["task_add", "task_set", "task_list"] {
            let tool = tools.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap();
            assert_eq!(tool["_meta"]["anthropic/alwaysLoad"], true, "{name}");
        }
        let add = tools.as_array().unwrap().iter().find(|t| t["name"] == "task_add").unwrap();
        assert_eq!(add["inputSchema"]["required"], json!(["text", "after"]));
    }

    /// Every tool, and whether it only reads: a new one has to be classed here.
    const READ_ONLY: &[(&str, bool)] = &[
        ("signal", false),
        ("history_search", true),
        ("history_event", true),
        ("topic_items", true),
        ("topic_list", true),
        ("message_topic", false),
        ("search_all", true),
        ("task_add", false),
        ("task_set", false),
        ("task_list", true),
        ("capture", false),
        ("list_sent", true),
        ("agent_models", true),
        ("agent_start", false),
        ("agent_wait", true),
        ("agent_send", false),
        ("agent_stop", false),
        ("listener_list", true),
        ("listener_read", false),
        ("listener_set", false),
        ("listener_propose", false),
    ];

    #[test]
    fn every_tool_declares_whether_it_only_reads() {
        let mut all = tools().as_array().unwrap().clone();
        all.extend([mcp_capture::tool(), mcp_sent::tool()]);
        all.extend(mcp_agents::tools());
        all.extend(mcp_listeners::tools());
        let declared: std::collections::BTreeMap<&str, bool> = all.iter().map(|t| (t["name"].as_str().unwrap(), t["annotations"]["readOnlyHint"].as_bool().unwrap())).collect();
        assert_eq!(declared, READ_ONLY.iter().copied().collect());
        for tool in all.iter().filter(|t| t["annotations"]["readOnlyHint"] == false) {
            assert_eq!(tool["annotations"]["destructiveHint"], false, "{}", tool["name"]);
        }
    }

    #[tokio::test]
    async fn without_the_worker_env_the_tools_list_still_answers() {
        let caller = super::super::uclient::MissingEnv("NIER_WORKER_TOKEN is not set".into());
        let list = handle(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            &caller,
        )
        .await
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 14);
        let call = handle(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "topic_items", "arguments": {}}}),
            &caller,
        )
        .await
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
        assert!(
            call["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("NIER_WORKER_TOKEN is not set")
        );
    }
}
