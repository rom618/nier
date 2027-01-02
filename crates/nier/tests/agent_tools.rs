mod common;

use common::{Env, env_with, wait_for};
use nier::cli::mcp;
use nier::cli::uclient::SocketCaller;
use nier::engine::EngineKind;
use nier::engine::EngineEventKind;
use nier::engine::profile::probe::EngineState;
use nier::services::agent_rules;
use nier::services::agent_runs::{Memory, Shared};
use nier::services::models::{Answer, ModelChoice};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Plenty;

impl Memory for Plenty {
    fn memory(&self) -> io::Result<(u64, u64)> {
        Ok((1 << 40, 1 << 39))
    }

    fn used_by(&self, _pid: u32) -> io::Result<u64> {
        Ok(0)
    }
}

struct Rig {
    env: Env,
    socket: std::path::PathBuf,
    thread: i64,
}

async fn rig(settings: Value) -> Rig {
    let mut env = env_with(|_| {}).await;
    env.state.runs = Arc::new(Shared::new(Arc::new(Plenty), Duration::from_millis(500)));
    env.state.agent_rules = Arc::new(agent_rules::parse(&json!({"settings": settings}).to_string()).unwrap());
    for (key, models) in [("codex", "gpt-example"), ("codex probe", "gpt-example"), ("claude-code probe", "sonnet"), ("pi", "prov/model-a"), ("pi probe", "prov/model-a"), ("agy", "gemini-example"), ("agy probe", "gemini-example")] {
        let choice = ModelChoice { id: models.into(), label: models.into(), group: "main".into(), provider: None };
        let answer = Answer { state: EngineState::Ready, models: Ok(vec![choice]), full_only: false };
        env.state.models.lock().await.insert(key.into(), Arc::new(tokio::sync::Mutex::new(Some((Instant::now(), answer)))));
    }
    let thread = env.new_thread("alpha").await;
    add_worker(&env, thread, 77, "tok-alpha").await;
    let socket = env.state.config.socket_path.clone();
    let (state, path) = (env.state.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    for _ in 0..100 {
        #[cfg(unix)]
        let ready = socket.exists();
        #[cfg(windows)]
        let ready = nier::platform::ipc::connect(&socket).await.is_ok();
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Rig { env, socket, thread }
}

async fn add_worker(env: &Env, thread: i64, id: i64, token: &str) {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, 'fake', ?, ?, 'warm', 1, 1)")
        .bind(id)
        .bind(thread)
        .bind(format!("nier-{id}"))
        .bind(token_hash(token))
        .execute(&env.state.pool)
        .await
        .unwrap();
}

impl Rig {
    async fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        let caller = SocketCaller { socket: self.socket.clone(), token: token.into() };
        mcp::handle(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}), &caller).await.unwrap()["result"].take()
    }

    async fn listed(&self, token: &str) -> usize {
        self.rpc(token, "tools/list", json!({})).await["tools"].as_array().unwrap().len()
    }

    /// The text of the answer, and whether it is an error.
    async fn tool_of(&self, token: &str, name: &str, arguments: Value) -> (String, bool) {
        let result = self.rpc(token, "tools/call", json!({"name": name, "arguments": arguments})).await;
        (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"] == true)
    }

    async fn tool(&self, name: &str, arguments: Value) -> String {
        let (text, failed) = self.tool_of("tok-alpha", name, arguments).await;
        assert!(!failed, "{name}: {text}");
        text
    }

    async fn refused(&self, token: &str, name: &str, arguments: Value) -> String {
        let (text, failed) = self.tool_of(token, name, arguments).await;
        assert!(failed, "{name}: {text}");
        text
    }

    async fn start_silent(&self) -> (String, String) {
        self.env.engine.set_silent(true);
        let said = self.tool("agent_start", ask()).await;
        let name = nier::engine::multi::run_name(EngineKind::Codex.id(), 1);
        self.env.wait_sent(&name, 1).await;
        wait_for("the run being started", async || !self.env.state.runs.is_starting(1)).await;
        (said, name)
    }
}

fn ask() -> Value {
    json!({"title": "look", "task": "look around", "engine": EngineKind::Codex.id(), "model": "gpt-example"})
}

fn free() -> Value {
    json!({"subagents.ask": "never"})
}

#[tokio::test]
async fn the_five_tools_are_listed_only_where_sub_agents_are_offered() {
    let rig = rig(free()).await;
    let without = rig.listed("wrong token").await;
    assert_eq!((without, rig.listed("tok-alpha").await), (14, 19));
    sqlx::query("UPDATE topics SET kind = 'chat'").execute(&rig.env.state.pool).await.unwrap();
    assert_eq!(rig.listed("tok-alpha").await, 15, "Chat has list_sent and none of the five");
    let why = rig.refused("tok-alpha", "agent_start", ask()).await;
    assert!(why.contains("not offered"), "{why}");

    let other = self::rig(json!({"subagents.offer": [EngineKind::Codex.id()]})).await;
    assert_eq!(other.listed("tok-alpha").await, 14);
}

#[tokio::test]
async fn an_agent_starts_reads_continues_and_stops_a_sub_agent() {
    let rig = rig(free()).await;
    let (said, name) = rig.start_silent().await;
    assert!(said.contains("sub-agent 1 \"look\" (Codex, gpt-example): running") && said.contains("Access full.") && !said.contains("network"), "{said}");
    let now = rig.tool("agent_wait", json!({"seconds": 0})).await;
    assert!(now.ends_with(": running"), "{now}");
    rig.env.engine.push(&name, EngineEventKind::AssistantText { text: "found it".into(), message_id: None, stop_reason: None });
    rig.env.engine.push(&name, EngineEventKind::TurnEnd);
    let done = rig.tool("agent_wait", json!({})).await;
    assert!(done.contains(": done\nfound it"), "{done}");
    assert_eq!(rig.tool("agent_wait", json!({})).await, "no sub-agent result is waiting");
    let again = rig.tool("agent_wait", json!({"ids": [1], "seconds": 0})).await;
    assert!(again.contains("found it"), "a result given is read again by its id: {again}");
    assert_eq!(rig.tool("agent_send", json!({"id": 1, "text": "more"})).await, "sent to sub-agent 1; its next result comes to you");
    assert_eq!(rig.tool("agent_stop", json!({"id": 1})).await, "sub-agent 1 stopped");
    assert_eq!(rig.refused("tok-alpha", "agent_stop", json!({"id": 1})).await, "already stopped");
    let row = nier::db::agent_runs::get(&rig.env.state.pool, 1).await.unwrap().unwrap();
    assert!(row.given_at.is_some(), "what the agent stopped is not sent back to it");
}

#[tokio::test]
async fn a_wait_ends_when_a_result_comes() {
    let rig = rig(free()).await;
    let (_, name) = rig.start_silent().await;
    let engine = rig.env.engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        engine.push(&name, EngineEventKind::AssistantText { text: "late".into(), message_id: None, stop_reason: None });
        engine.push(&name, EngineEventKind::TurnEnd);
    });
    let waited = rig.tool("agent_wait", json!({"seconds": 600})).await;
    assert!(waited.contains("late"), "{waited}");
}

#[tokio::test]
async fn another_conversations_sub_agent_is_not_found() {
    let rig = rig(free()).await;
    rig.start_silent().await;
    let other = rig.env.new_thread("beta").await;
    assert_ne!(other, rig.thread);
    add_worker(&rig.env, other, 78, "tok-beta").await;
    for (name, arguments) in [("agent_wait", json!({"ids": [1], "seconds": 0})), ("agent_send", json!({"id": 1, "text": "x"})), ("agent_stop", json!({"id": 1}))] {
        let why = rig.refused("tok-beta", name, arguments).await;
        assert!(why.contains("not found"), "{name}: {why}");
    }
    wait_for("the run still working", async || nier::db::agent_runs::count_running(&rig.env.state.pool, Some(rig.thread)).await.unwrap() == 1).await;
}

#[tokio::test]
async fn what_is_missing_from_a_start_is_named() {
    let rig = rig(free()).await;
    for (left_out, said) in [("model", "model is required: agent_models lists them"), ("engine", "engine is required: agent_models lists them"), ("title", "title is required"), ("task", "task is required")] {
        let mut arguments = ask();
        arguments.as_object_mut().unwrap().remove(left_out);
        assert_eq!(rig.refused("tok-alpha", "agent_start", arguments).await, said);
    }
}

#[tokio::test]
async fn an_engine_is_taken_by_its_usual_name_and_an_unknown_word_gets_the_list() {
    let rig = rig(free()).await;
    let models = rig.tool("agent_models", json!({"engine": "antigravity"})).await;
    assert!(models.starts_with("Antigravity (engine \"agy\")"), "{models}");
    let mut arguments = ask();
    arguments["engine"] = json!("gpt");
    assert_eq!(rig.refused("tok-alpha", "agent_start", arguments).await, "gpt is not an engine: claude-code, codex, agy or pi");
}

#[tokio::test]
async fn a_level_this_computer_refuses_is_not_offered_and_the_reason_is_said() {
    let rig = rig(free()).await;
    rig.env.state.models.lock().await["codex probe"].lock().await.as_mut().unwrap().1.full_only = true;
    let said = "Codex on this computer only runs with its managed profile: `full` only";
    let from_automatic = rig.tool("agent_models", json!({"engine": "codex"})).await;
    assert!(from_automatic.contains(said) && !from_automatic.contains("cannot give"), "{from_automatic}");
    assert!(!from_automatic.contains("highest access") && !from_automatic.contains("work"), "{from_automatic}");
    sqlx::query("UPDATE topics SET perm_mode = 'plan'").execute(&rig.env.state.pool).await.unwrap();
    let from_asking = rig.tool("agent_models", json!({"engine": "codex"})).await;
    assert!(from_asking.contains(&format!("{said}, which this conversation cannot give")), "{from_asking}");
    sqlx::query("UPDATE threads SET engine = 'codex' WHERE id = ?").bind(rig.thread).execute(&rig.env.state.pool).await.unwrap();
    let from_codex = rig.tool("agent_models", json!({"engine": "codex"})).await;
    assert!(from_codex.contains(said) && !from_codex.contains("cannot give") && !from_codex.contains("network below full"), "{from_codex}");
}

#[tokio::test]
async fn antigravity_is_listed_as_full_only() {
    let rig = rig(free()).await;
    sqlx::query("UPDATE threads SET engine = 'codex' WHERE id = ?").bind(rig.thread).execute(&rig.env.state.pool).await.unwrap();
    let models = rig.tool("agent_models", json!({"engine": "agy"})).await;
    assert!(models.contains("models: gemini-example") && models.contains("  Antigravity cannot be limited: ask for full"), "{models}");
    assert!(!models.contains("highest access") && !models.contains("cannot give") && !models.contains("network"), "{models}");
}

#[tokio::test]
async fn a_cap_is_spoken_of_only_when_one_is_set() {
    let rig = rig(free()).await;
    let models = rig.tool("agent_models", json!({})).await;
    for words in ["Codex (engine \"", "models: gpt-example", "highest access from here: full; network on request", "models: opus, sonnet", "highest access from here: full; no network below full", "Antigravity cannot be limited: ask for full"] {
        assert!(models.contains(words), "{words}: {models}");
    }
    assert!(!models.contains("cannot give") && !models.contains("ask the person"), "{models}");
    let (started, _) = rig.start_silent().await;
    let waiting = rig.tool("agent_wait", json!({"seconds": 0})).await;
    for text in [models, started, waiting] {
        for word in ["limit of", "max_per", "at most", "at once"] {
            assert!(!text.to_lowercase().contains(word), "{word}: {text}");
        }
    }
    let capped = self::rig(json!({"subagents.ask": "never", "subagents.max_per_conversation": 3})).await;
    let models = capped.tool("agent_models", json!({"engine": EngineKind::Codex.id()})).await;
    assert!(models.contains("limit of 3 per conversation (subagents.max_per_conversation)") && !models.contains("sonnet"), "{models}");
}

#[tokio::test]
async fn agent_models_says_which_models_to_ask_the_person_about() {
    let rig = rig(json!({"subagents.ask_for": "other_family"})).await;
    let models = rig.tool("agent_models", json!({})).await;
    assert!(models.contains("ask the person first (then pass their words in user_words): gpt-example"), "{models}");
    assert!(!models.contains("user_words): sonnet"), "{models}");
}
