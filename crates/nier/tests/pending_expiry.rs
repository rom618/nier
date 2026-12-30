mod common;
use nier::cli::hook;
use nier::cli::uclient::SocketCaller;
use nier::engine::{EngineEventKind, InputBox, Key};
use nier::services::bugs::BugKind;
use nier::db::{now_ms, pending as pq};
use nier::services::pending::{self, AnswerIn};
use nier::services::{live, workers};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

async fn warm(env: &common::Env, name: &str) -> (i64, i64, String) {
    let thread = env.new_thread(name).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.wait_events(thread, 2).await;
    let worker: i64 = sqlx::query_scalar("SELECT id FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    let spec = env.engine.spec(&format!("nier-{worker}")).unwrap();
    let token = spec.env.iter().find(|(k, _)| k == "NIER_WORKER_TOKEN").unwrap().1.clone();
    (thread, worker, token)
}

async fn left_open(env: &common::Env, thread: i64, worker: i64, kind: &str, payload: &Value) -> i64 {
    let id = pq::insert(&env.state.pool, thread, Some(worker), kind, &payload.to_string(), now_ms()).await.unwrap();
    pending::mirror_pending(&env.state, thread, id, kind, payload).await.unwrap();
    id
}

fn restarted(env: &common::Env) -> nier::AppState {
    nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone())
}

async fn item_of(env: &common::Env, pending_id: i64) -> nier::db::items::ItemRow {
    nier::db::items::by_pending(&env.state.pool, pending_id).await.unwrap().unwrap()
}

async fn key_live(env: &common::Env, worker: i64) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_keys WHERE name = ? AND revoked IS NULL").bind(format!("worker-{worker}")).fetch_one(&env.state.pool).await.unwrap() == 1
}

fn notices(events: &[Value]) -> Vec<String> {
    events.iter().filter(|e| e["kind"] == "notice").map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_permission_held_across_a_restart_stays_open_and_its_answer_reaches_the_hook_that_asks_again() {
    let env = common::env().await;
    let (thread, worker, token) = warm(&env, "job").await;
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}, "session_id": "s"});
    let id = left_open(&env, thread, worker, "permission", &payload).await;
    let fresh = restarted(&env);
    let socket = env.dir.path().join("restarted.sock");
    let c = SocketCaller { socket: socket.clone(), token };
    let stdin = payload.to_string();
    let hook_run = tokio::spawn(async move { hook::run_with(&stdin, &c, Duration::from_millis(20), Duration::from_secs(20)).await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!hook_run.is_finished(), "the hook keeps asking while Nier is down");
    workers::rebuild(&fresh).await.unwrap();
    assert!(fresh.workers.get(thread).is_some());
    let served = fresh.clone();
    let path = socket.clone();
    tokio::spawn(async move { nier::internal::serve_at(served, &path).await.unwrap() });
    for _ in 0..400 {
        if fresh.pending_waiters.holds(id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(fresh.pending_waiters.holds(id), "the hook came back to the same pending");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM pending").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rows, 1);
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 0);
    assert_eq!(item_of(&env, id).await.state, "open");
    let thread_row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_eq!(live::thread_live(&fresh, &thread_row).await.unwrap(), "blocked_on_you");
    assert!(key_live(&env, worker).await, "a reattached worker keeps its agent key");
    nier::services::agent_keys::revoke_orphan_worker_keys(&env.state.pool).await.unwrap();
    assert!(key_live(&env, worker).await, "the sweep revokes only keys of dead workers");
    let out = pending::answer(&fresh, id, AnswerIn { allow: Some(true), ..Default::default() }, "sess").await.unwrap();
    assert!(out.delivered);
    let decision = hook_run.await.unwrap();
    assert_eq!(decision["hookSpecificOutput"]["decision"]["behavior"], "allow");
    assert_eq!(item_of(&env, id).await.state, "closed");
}

#[tokio::test]
async fn a_dead_worker_expires_its_permission_and_form_but_not_a_plain_question() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let perm = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build", "description": "Remove the build folder"}})).await;
    let form_payload = pending::ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [{"question": "Which db?", "header": "DB", "options": [{"label": "pg"}]}]}})).unwrap();
    let form = left_open(&env, thread, worker, "question", &form_payload).await;
    let plain = left_open(&env, thread, worker, "question", &json!({"verb": "question", "text": "Ship it?", "choices": ["y", "n"]})).await;
    env.engine.die(&format!("nier-{worker}"));
    let fresh = restarted(&env);
    workers::rebuild(&fresh).await.unwrap();
    assert_eq!(fresh.workers.len(), 0);
    assert!(!key_live(&env, worker).await);
    for id in [perm, form] {
        let row = pq::get(&env.state.pool, id).await.unwrap().unwrap();
        assert!(row.answered.is_some(), "pending {id} expired");
        let item = item_of(&env, id).await;
        assert_eq!((item.state.as_str(), item.closed_line.as_deref()), ("closed", Some("expired")));
    }
    assert_eq!(item_of(&env, plain).await.state, "open", "a plain question is answered by a message, which starts a new worker");
    let shown = notices(&env.events(thread).await);
    assert!(shown.contains(&pending::expired_notice("Remove the build folder", pending::WHY_WORKER_DEAD)), "{shown:?}");
    assert!(shown.contains(&pending::expired_notice("Which db?", pending::WHY_WORKER_DEAD)), "{shown:?}");
    let (s, _) = env.call("POST", &format!("/api/items/{}/answer", item_of(&env, perm).await.id), Some(json!({"choice": "allow"}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn a_restart_whose_hook_never_comes_back_expires_the_permission_and_unblocks_the_thread() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let id = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "make deploy"}})).await;
    let fresh = restarted(&env);
    workers::rebuild(&fresh).await.unwrap();
    assert!(fresh.workers.get(thread).is_some());
    assert_eq!(item_of(&env, id).await.state, "open", "kept while its hook may still come back");
    assert!(key_live(&env, worker).await);
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 1);
    assert_eq!(pq::count_open_for_thread(&env.state.pool, thread).await.unwrap(), 0);
    let thread_row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_ne!(live::thread_live(&fresh, &thread_row).await.unwrap(), "blocked_on_you");
    let shown = notices(&env.events(thread).await);
    assert!(shown.contains(&pending::expired_notice("Run Bash: make deploy", pending::WHY_NOT_ASKED_AGAIN)), "{shown:?}");
}

fn form_input() -> Value {
    json!({"questions": [{"question": "Pick a color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}], "multiSelect": false}]})
}

/// A named pipe is not a file: on Windows it is ready once it can be opened.
async fn listening(socket: &std::path::Path) -> bool {
    #[cfg(unix)]
    return socket.exists();
    #[cfg(windows)]
    return nier::platform::ipc::connect(socket).await.is_ok();
}

async fn serve(env: &common::Env) -> std::path::PathBuf {
    let socket = env.state.config.socket_path.clone();
    let (state, path) = (env.state.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    common::wait_for("the socket", async || listening(&socket).await).await;
    socket
}

async fn ask_through_hook(env: &common::Env, socket: &std::path::Path, token: &str) -> (nier::platform::ipc::Stream, i64) {
    let mut stream = nier::platform::ipc::connect(socket).await.unwrap();
    let body = json!({"hook_event_name": "PermissionRequest", "tool_name": "AskUserQuestion", "tool_input": form_input(), "session_id": "s"}).to_string();
    let req = format!("POST /internal/permission HTTP/1.1\r\nHost: nier\r\nX-Nier-Worker: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut id = 0;
    common::wait_for("the form to open", async || {
        let open = pq::list_open(&env.state.pool).await.unwrap();
        id = open.first().map(|r| r.id).unwrap_or(0);
        id != 0
    })
    .await;
    common::wait_for("its item", async || nier::db::items::by_pending(&env.state.pool, id).await.unwrap().is_some()).await;
    (stream, id)
}

async fn kept_form(env: &common::Env, name: &str) -> (i64, i64, String, i64) {
    let (thread, worker, token) = warm(env, name).await;
    let socket = serve(env).await;
    let (stream, id) = ask_through_hook(env, &socket, &token).await;
    let engine_name = format!("nier-{worker}");
    env.engine.set_input_box(&engine_name, InputBox::Dialog);
    drop(stream);
    common::wait_for("the hook loss", async || env.sink.count_of(BugKind::PermissionHookLost) == 1).await;
    common::wait_for("the form to be flagged as kept", async || pq::get(&env.state.pool, id).await.unwrap().unwrap().hook_lost).await;
    (thread, worker, engine_name, id)
}

#[tokio::test]
async fn a_form_whose_hook_ended_with_its_dialog_on_screen_stays_open() {
    let env = common::env().await;
    let (thread, _, _, id) = kept_form(&env, "job").await;
    assert!(pq::get(&env.state.pool, id).await.unwrap().unwrap().answered.is_none());
    assert_eq!(item_of(&env, id).await.state, "open");
    let shown = notices(&env.events(thread).await);
    assert!(!shown.iter().any(|n| n.contains("expired")), "{shown:?}");
}

#[tokio::test]
async fn a_kept_form_is_answered_by_closing_its_dialog_and_sending_the_answers() {
    let env = common::env().await;
    let (thread, _, name, id) = kept_form(&env, "job").await;
    let item = item_of(&env, id).await;
    let (s, _) = env.call("POST", &format!("/api/items/{}/answer", item.id), Some(json!({"answers": {"Pick a color?": "Blue"}}))).await;
    assert_eq!(s, 200);
    assert!(env.engine.pressed(&name).contains(&Key::Escape));
    let sent = env.wait_sent(&name, 3).await;
    assert!(sent.last().unwrap().contains(&format!("Answers to question #{id}: 1: Blue")), "{sent:?}");
    common::wait_for("the answers to be delivered", async || env.events(thread).await.iter().any(|e| e["body"]["text"].as_str().is_some_and(|t| t.contains("Answers to question")) && e["body"]["delivery"] == "delivered")).await;
}

#[tokio::test]
async fn typing_over_a_kept_form_closes_its_dialog_and_tells_the_agent_which_form() {
    let env = common::env().await;
    let (thread, _, name, id) = kept_form(&env, "job").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "actually red"}))).await;
    assert_eq!(s, 200);
    assert!(env.engine.pressed(&name).contains(&Key::Escape));
    let sent = env.wait_sent(&name, 3).await;
    assert!(sent.iter().any(|t| t.contains(&format!("Question #{id} was a form:"))), "{sent:?}");
    let item = item_of(&env, id).await;
    assert_eq!((item.state.as_str(), item.closed_line.as_deref()), ("closed", Some(pending::OVERTAKEN_LINE)));
}

#[tokio::test]
async fn a_restart_keeps_a_kept_form_only_while_its_dialog_is_on_screen() {
    let env = common::env().await;
    let (_, _, name, id) = kept_form(&env, "job").await;
    let fresh = restarted(&env);
    workers::rebuild(&fresh).await.unwrap();
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 0);
    assert_eq!(item_of(&env, id).await.state, "open");
    env.engine.set_input_box(&name, InputBox::Text(String::new()));
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 1);
    let shown = notices(&env.events(pq::get(&env.state.pool, id).await.unwrap().unwrap().thread_id).await);
    assert!(shown.contains(&pending::expired_notice("Pick a color?", pending::WHY_NOT_ASKED_AGAIN)), "{shown:?}");
}

#[tokio::test]
async fn a_kept_form_answered_in_the_terminal_is_closed() {
    let env = common::env().await;
    let (thread, _, name, id) = kept_form(&env, "job").await;
    env.engine.push(&name, EngineEventKind::ToolCall { id: "toolu_q".into(), name: "AskUserQuestion".into(), input: form_input() });
    env.engine.push(&name, EngineEventKind::ToolResult { tool_use_id: "toolu_q".into(), content: "answered".into(), is_error: false });
    common::wait_for("the kept form to close", async || pq::get(&env.state.pool, id).await.unwrap().unwrap().answered.is_some()).await;
    let wanted = pending::expired_notice("Pick a color?", pending::WHY_ANSWERED_IN_TERMINAL);
    common::wait_for("the expiry notice", async || notices(&env.events(thread).await).contains(&wanted)).await;
    assert_eq!(item_of(&env, id).await.state, "closed");
}

#[tokio::test]
async fn a_dialog_with_no_form_is_adopted_once_as_a_kept_form() {
    let env = common::env().await;
    let (thread, _, _) = warm(&env, "job").await;
    let name = env.engine.names()[0].clone();
    env.engine.push(&name, EngineEventKind::ToolCall { id: "toolu_q".into(), name: "AskUserQuestion".into(), input: form_input() });
    common::wait_for("the call to be stored", async || nier::db::events::open_ask_call(&env.state.pool, thread).await.unwrap().is_some()).await;
    assert_eq!(nier::services::pending_kept::adopt_open_dialogs(&env.state).await.unwrap(), 0);
    env.engine.set_input_box(&name, InputBox::Dialog);
    assert_eq!(nier::services::pending_kept::adopt_open_dialogs(&env.state).await.unwrap(), 1);
    let open = pq::list_open_for_thread(&env.state.pool, thread).await.unwrap();
    assert_eq!(open.len(), 1);
    let (row, payload) = (&open[0], serde_json::from_str::<Value>(&open[0].payload_json).unwrap());
    assert_eq!((row.kind.as_str(), row.hook_lost), ("question", true));
    assert_eq!(payload["questions"], form_input()["questions"]);
    let item = item_of(&env, row.id).await;
    assert_eq!(item.state, "open");
    assert_eq!(nier::services::pending_kept::adopt_open_dialogs(&env.state).await.unwrap(), 0);
}

#[tokio::test]
async fn an_adopted_form_answered_in_the_terminal_closes_after_a_restart_and_only_its_own_form() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let name = format!("nier-{worker}");
    env.engine.push(&name, EngineEventKind::ToolCall { id: "toolu_q".into(), name: "AskUserQuestion".into(), input: form_input() });
    common::wait_for("the call to be stored", async || nier::db::events::open_ask_call(&env.state.pool, thread).await.unwrap().is_some()).await;
    env.engine.set_input_box(&name, InputBox::Dialog);
    assert_eq!(nier::services::pending_kept::adopt_open_dialogs(&env.state).await.unwrap(), 1);
    let other = json!({"verb": "question", "text": "Other?", "questions": [{"question": "Other?", "header": "O", "options": [{"label": "x"}]}], "blocking": true, "choices": [], "allow_other": true});
    let newer = left_open(&env, thread, worker, "question", &other).await;
    pq::set_hook_lost(&env.state.pool, newer, true).await.unwrap();
    env.state.workers.get(thread).unwrap().status_for_tests().turn.tools.clear();
    env.engine.push(&name, EngineEventKind::ToolResult { tool_use_id: "toolu_q".into(), content: "answered".into(), is_error: false });
    common::wait_for("the adopted form to close", async || pq::list_open_for_thread(&env.state.pool, thread).await.unwrap().len() == 1).await;
    assert_eq!(pq::list_open_for_thread(&env.state.pool, thread).await.unwrap()[0].id, newer);
}

#[tokio::test]
async fn a_message_held_behind_a_dialog_with_no_form_makes_the_form_appear() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let name = format!("nier-{worker}");
    env.engine.push(&name, EngineEventKind::ToolCall { id: "toolu_q".into(), name: "AskUserQuestion".into(), input: form_input() });
    common::wait_for("the call to be stored", async || nier::db::events::open_ask_call(&env.state.pool, thread).await.unwrap().is_some()).await;
    env.engine.set_input_box(&name, InputBox::Dialog);
    let (s, out) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hello"}))).await;
    assert_eq!(s, 200);
    assert!(out["held_id"].as_i64().is_some(), "{out}");
    let open = pq::list_open_for_thread(&env.state.pool, thread).await.unwrap();
    assert_eq!((open.len(), open[0].hook_lost), (1, true));
}

#[tokio::test]
async fn a_dialog_that_will_not_close_keeps_its_form_and_holds_the_message_with_the_form_note() {
    let env = common::env().await;
    let (thread, _, name, id) = kept_form(&env, "job").await;
    env.engine.set_escape_ignored(true);
    let (s, out) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "actually red"}))).await;
    assert_eq!(s, 200);
    assert!(out["held_id"].as_i64().is_some(), "{out}");
    assert_eq!(pq::get(&env.state.pool, id).await.unwrap().unwrap().answered, None);
    assert_eq!(item_of(&env, id).await.state, "open");
    let (_, held) = env.call("GET", &format!("/api/threads/{thread}/held"), None).await;
    let text = held[0]["text"].as_str().unwrap();
    assert!(text.contains(&format!("Question #{id} was a form:")) && text.ends_with("actually red"), "{text}");
    assert_eq!(env.engine.sent(&name).len(), 2);
}

async fn question_item(env: &common::Env, pending_id: i64) -> Value {
    let item_id = item_of(env, pending_id).await.id;
    let (_, list) = env.call("GET", "/api/items", None).await;
    list.as_array().unwrap().iter().find(|i| i["id"] == item_id).unwrap().clone()
}

#[tokio::test]
async fn the_text_drawn_above_a_question_is_shown_with_its_form_and_ends_with_it() {
    let env = common::env().await;
    let (_, worker, token) = warm(&env, "job").await;
    let name = format!("nier-{worker}");
    env.engine.set_input_box(&name, InputBox::Dialog);
    env.engine.set_dialog_text(&name, "Two proposals.\n\n- first\n- second");
    let socket = serve(&env).await;
    let (_stream, id) = ask_through_hook(&env, &socket, &token).await;
    let mut shown = Value::Null;
    common::wait_for("the preface", async || {
        shown = question_item(&env, id).await["preface"].clone();
        !shown.is_null()
    })
    .await;
    assert_eq!(shown, "Two proposals.\n\n- first\n- second");
    let row = pq::get(&env.state.pool, id).await.unwrap().unwrap();
    assert!(row.payload_json.contains("Two proposals."));
}

#[tokio::test]
async fn a_question_with_no_text_above_it_has_no_preface() {
    let env = common::env().await;
    let (_, worker, token) = warm(&env, "job").await;
    let name = format!("nier-{worker}");
    env.engine.set_input_box(&name, InputBox::Dialog);
    let socket = serve(&env).await;
    let (_stream, id) = ask_through_hook(&env, &socket, &token).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(question_item(&env, id).await["preface"].is_null());
}

async fn reasked_after_a_restart(env: &common::Env, preface: Option<&str>) -> (nier::platform::ipc::Stream, i64) {
    let (thread, worker, token) = warm(env, "job").await;
    let mut form = pending::ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": form_input(), "session_id": "s"})).unwrap();
    if let Some(text) = preface {
        form["preface"] = json!(text);
    }
    let id = left_open(env, thread, worker, "question", &form).await;
    let name = format!("nier-{worker}");
    env.engine.set_input_box(&name, InputBox::Dialog);
    env.engine.set_dialog_text(&name, "Read after the restart.");
    let fresh = restarted(env);
    workers::rebuild(&fresh).await.unwrap();
    let socket = env.dir.path().join("restarted.sock");
    let (served, path) = (fresh.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(served, &path).await.unwrap() });
    common::wait_for("the socket", async || listening(&socket).await).await;
    let (stream, asked) = ask_through_hook(env, &socket, &token).await;
    assert_eq!(asked, id);
    common::wait_for("the hook to hold the same form", async || fresh.pending_waiters.holds(id)).await;
    (stream, id)
}

#[tokio::test]
async fn a_form_asked_again_after_a_restart_gets_the_preface_it_never_had() {
    let env = common::env().await;
    let (_stream, id) = reasked_after_a_restart(&env, None).await;
    common::wait_for("the preface", async || question_item(&env, id).await["preface"] == "Read after the restart.").await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM pending").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn a_form_asked_again_after_a_restart_keeps_the_preface_it_has() {
    let env = common::env().await;
    let (_stream, id) = reasked_after_a_restart(&env, Some("Read before.")).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(question_item(&env, id).await["preface"], "Read before.");
}

#[tokio::test]
async fn a_permission_claude_code_gave_up_on_expires_and_only_its_own() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let name = format!("nier-{worker}");
    let input = json!({"command": "rm -f $T/a*"});
    env.engine.push(&name, EngineEventKind::ToolCall { id: "toolu_rm".into(), name: "Bash".into(), input: input.clone() });
    common::wait_for("the call to be stored", async || nier::db::events::tool_pair(&env.state.pool, thread, "toolu_rm").await.unwrap().0.is_some()).await;
    let given_up = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": input})).await;
    let other = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await;
    env.engine.push(&name, EngineEventKind::ToolResult { tool_use_id: "toolu_rm".into(), content: "Permission for this command was denied".into(), is_error: true });
    common::wait_for("the permission to expire", async || pq::get(&env.state.pool, given_up).await.unwrap().unwrap().answered.is_some()).await;
    let row = pq::get(&env.state.pool, given_up).await.unwrap().unwrap();
    assert!(row.answer_json.unwrap().contains("expired"));
    common::wait_for("the item to close", async || item_of(&env, given_up).await.state == "closed").await;
    common::wait_for("the notice", async || notices(&env.events(thread).await).iter().any(|n| n.ends_with("ask the agent to run it again if it is still needed.") && n.contains(pending::WHY_GIVEN_UP))).await;
    assert_eq!(pq::get(&env.state.pool, other).await.unwrap().unwrap().answered, None);
    assert_eq!(item_of(&env, other).await.state, "open");
}

struct Reopened {
    thread: i64,
    worker: i64,
    id: i64,
    state: nier::AppState,
}

/// A request asked by the hook `h1`, whose server went away; the new one has not heard from it yet.
async fn cut_by_a_restart(env: &common::Env, kind: &str, payload: &Value) -> Reopened {
    let (thread, worker, _) = warm(env, "job").await;
    let id = left_open(env, thread, worker, kind, payload).await;
    let state = restarted(env);
    workers::rebuild(&state).await.unwrap();
    Reopened { thread, worker, id, state }
}

fn bash(command: &str, hook: &str) -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": command}, "session_id": "s", "hook_id": hook})
}

fn form_asked(hook: &str) -> Value {
    json!({"tool_name": "AskUserQuestion", "tool_input": form_input(), "session_id": "s", "hook_id": hook})
}

async fn asks_again(r: &Reopened, payload: Value) -> pending::Decision {
    tokio::time::timeout(Duration::from_secs(5), pending::hold_permission(&r.state, r.thread, r.worker, payload)).await.expect("the hook was asked again instead of answered").unwrap()
}

fn choice(id: &str) -> AnswerIn {
    AnswerIn { choice: Some(id.into()), ..Default::default() }
}

#[tokio::test]
async fn an_answer_given_before_the_hook_is_back_reaches_it_when_it_asks_again() {
    for (answer, allow) in [("allow", true), ("deny", false)] {
        let env = common::env().await;
        let r = cut_by_a_restart(&env, "permission", &bash("make deploy", "h1")).await;
        assert!(!pending::answer(&r.state, r.id, choice(answer), "sess").await.unwrap().delivered);
        assert_eq!(item_of(&env, r.id).await.state, "closed");
        assert_eq!(asks_again(&r, bash("make deploy", "h1")).await.allow, allow);
        assert_eq!(pq::list_open(&env.state.pool).await.unwrap().len(), 0, "it is not asked twice");
        assert_eq!(pending::expire_unheld(&r.state).await.unwrap(), 0);
        assert!(notices(&env.events(r.thread).await).is_empty());
    }
}

#[tokio::test]
async fn an_early_allow_always_keeps_its_rule_and_an_early_comment_follows_the_permission() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "permission", &bash("make deploy", "h1")).await;
    pending::answer(&r.state, r.id, AnswerIn { text: Some("then tag it".into()), ..choice("allow_always") }, "sess").await.unwrap();
    let comments = || env.engine.sent(&format!("nier-{}", r.worker)).iter().filter(|t| t.contains("then tag it")).count();
    assert_eq!(comments(), 0, "not before the agent has its permission");
    let decision = asks_again(&r, bash("make deploy", "h1")).await;
    assert_eq!(decision.updated_permissions[0]["rules"][0]["ruleContent"], "make deploy");
    let rules: i64 = sqlx::query_scalar("SELECT count(*) FROM perm_rules").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rules, 1);
    common::wait_for("the comment", async || comments() == 1).await;
    assert!(asks_again(&r, bash("make deploy", "h1")).await.allow, "cut again before it read the answer");
    assert_eq!(comments(), 1);
}

#[tokio::test]
async fn an_early_form_answer_and_an_early_message_reach_the_hook_too() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "question", &pending::ask_form(&form_asked("h1")).unwrap()).await;
    let answers = [("Pick a color?".to_string(), "Blue".to_string())].into();
    pending::answer(&r.state, r.id, AnswerIn { answers: Some(answers), ..Default::default() }, "sess").await.unwrap();
    assert_eq!(asks_again(&r, form_asked("h1")).await.updated_input.unwrap()["answers"]["Pick a color?"], "Blue");
    assert!(!env.events(r.thread).await.iter().any(|e| e["body"]["text"].as_str().is_some_and(|t| t.contains("Answers to question"))), "said once, to the hook");

    let env = common::env().await;
    let r = cut_by_a_restart(&env, "question", &pending::ask_form(&form_asked("h1")).unwrap()).await;
    nier::services::pending_overtake::overtake_thread(&r.state, r.thread, &[]).await.unwrap();
    let decision = asks_again(&r, form_asked("h1")).await;
    assert!(!decision.allow && decision.interrupt);
    assert_eq!(decision.message.as_deref(), Some(nier::services::pending_overtake::TAKEOVER_DENY));
}

#[tokio::test]
async fn an_early_answer_never_fits_another_request_even_the_same_command() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "permission", &bash("make deploy", "h1")).await;
    pending::answer(&r.state, r.id, choice("allow"), "sess").await.unwrap();
    let (state, thread, worker) = (r.state.clone(), r.thread, r.worker);
    let other = tokio::spawn(async move { pending::hold_permission(&state, thread, worker, bash("make deploy", "h2")).await.unwrap() });
    common::wait_for("the second request to be asked", async || pq::list_open(&env.state.pool).await.unwrap().len() == 1).await;
    let second = pq::list_open(&env.state.pool).await.unwrap()[0].id;
    assert_ne!(second, r.id);
    common::wait_for("its hook to be held", async || r.state.pending_waiters.holds(second)).await;
    assert!(asks_again(&r, bash("make deploy", "h1")).await.allow);
    assert!(!other.is_finished());
    pending::answer(&r.state, second, choice("deny"), "sess").await.unwrap();
    assert!(!other.await.unwrap().allow);
}

#[tokio::test]
async fn two_identical_requests_cut_together_each_get_their_own_answer() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "permission", &bash("make deploy", "h1")).await;
    let second = left_open(&env, r.thread, r.worker, "permission", &bash("make deploy", "h2")).await;
    let (state, thread, worker) = (r.state.clone(), r.thread, r.worker);
    let back = tokio::spawn(async move { pending::hold_permission(&state, thread, worker, bash("make deploy", "h2")).await.unwrap() });
    common::wait_for("the second hook", async || r.state.pending_waiters.holds(second)).await;
    pending::answer(&r.state, r.id, choice("deny"), "sess").await.unwrap();
    pending::answer(&r.state, second, choice("allow"), "sess").await.unwrap();
    assert!(back.await.unwrap().allow);
    assert!(!asks_again(&r, bash("make deploy", "h1")).await.allow);
}

#[tokio::test]
async fn an_early_answer_whose_hook_never_comes_back_is_said_and_no_longer_kept() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "permission", &bash("make deploy", "h1")).await;
    pending::answer(&r.state, r.id, choice("allow"), "sess").await.unwrap();
    let form = left_open(&env, r.thread, r.worker, "question", &pending::ask_form(&form_asked("h3")).unwrap()).await;
    pending::answer(&r.state, form, AnswerIn { answers: Some([("Pick a color?".to_string(), "Blue".to_string())].into()), ..Default::default() }, "sess").await.unwrap();
    pending::expire_unheld(&r.state).await.unwrap();
    pending::expire_unheld(&r.state).await.unwrap();
    let answers = |t: &str| t.contains(&format!("Answers to question #{form}: 1: Blue"));
    let shown = |events: &[Value], kind: &str| events.iter().filter(|e| e["kind"] == kind && e["body"]["text"].as_str().is_some_and(answers)).count();
    common::wait_for("the agent's reply to the answers", async || shown(&env.events(r.thread).await, "assistant_text") > 0).await;
    env.settle(r.thread).await;
    let events = env.events(r.thread).await;
    let wanted = nier::services::pending_answer::undelivered_notice("Run Bash: make deploy");
    assert_eq!(notices(&events).iter().filter(|n| **n == wanted).count(), 1, "{:?}", notices(&events));
    assert_eq!(shown(&events, "user_text"), 1);
    assert_eq!(env.engine.sent(&format!("nier-{}", r.worker)).iter().filter(|t| answers(t)).count(), 1);
    assert!(pq::list_early(&env.state.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_hook_back_after_its_answers_went_as_a_message_does_not_give_them_a_second_time() {
    let env = common::env().await;
    let r = cut_by_a_restart(&env, "question", &pending::ask_form(&form_asked("h1")).unwrap()).await;
    pending::answer(&r.state, r.id, AnswerIn { answers: Some([("Pick a color?".to_string(), "Blue".to_string())].into()), ..Default::default() }, "sess").await.unwrap();
    pending::expire_unheld(&r.state).await.unwrap();
    env.wait_sent(&format!("nier-{}", r.worker), 3).await;
    let decision = asks_again(&r, form_asked("h1")).await;
    assert!(!decision.allow && decision.updated_input.is_none(), "{decision:?}");
    assert_eq!(decision.message.as_deref(), Some(nier::services::pending_answer::ALREADY_SENT));
}
