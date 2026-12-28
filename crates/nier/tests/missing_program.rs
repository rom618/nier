mod common;
use serde_json::{Value, json};

const ENGINES: [(&str, &str, &str); 4] = [("claude-code", "Claude Code", "NIER_CLAUDE_BIN"), ("pi", "pi", "NIER_PI_BIN"), ("codex", "Codex", "NIER_CODEX_BIN"), ("agy", "Antigravity", "NIER_AGY_BIN")];

fn missing(name: &str, setting: &str) -> String {
    let page = match setting {
        "NIER_CLAUDE_BIN" => "https://code.claude.com/docs/en/setup",
        "NIER_PI_BIN" => "https://pi.dev",
        "NIER_CODEX_BIN" => "https://github.com/openai/codex",
        _ => "https://antigravity.google/docs/cli-install",
    };
    format!("{name} is not installed on this computer: install it from {page}, or set {setting} to its path")
}

async fn env_with_programs(program: &str) -> common::Env {
    let program = program.to_string();
    common::env_with(|c| {
        c.claude_bin = program.clone();
        c.pi_bin = program.clone();
        c.codex_bin = program.clone();
        c.agy_bin = program;
        c.models_command = None;
    })
    .await
}

async fn listed(env: &common::Env, engine: &str) -> Value {
    let (_, list) = env.call("GET", "/api/engines", None).await;
    list.as_array().unwrap().iter().find(|e| e["name"] == engine).unwrap().clone()
}

#[tokio::test]
async fn a_message_to_a_missing_program_fails_at_once_and_goes_through_once_it_is_installed() {
    for (engine, name, setting) in ENGINES {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(if cfg!(windows) { "engine.cmd" } else { "engine" });
        let env = env_with_programs(&program.display().to_string()).await;
        let thread = env.new_thread("job").await;
        sqlx::query("UPDATE threads SET engine = ? WHERE id = ?").bind(engine).bind(thread).execute(&env.state.pool).await.unwrap();

        let (_, sent) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
        let id = sent["event_id"].as_i64().unwrap();
        let failed = env.wait_delivery(thread, id, "failed").await;
        assert_eq!(failed["body"]["error"], missing(name, setting), "{engine}");
        assert!(env.engine.names().is_empty(), "{engine}: a worker was started");
        let view = listed(&env, engine).await;
        assert_eq!((&view["models"], &view["models_error"]), (&json!([]), &json!(missing(name, setting))), "{engine}");

        common::fake_program(dir.path(), "engine", "exit 0");
        env.call("POST", &format!("/api/threads/{thread}/messages/{id}/retry"), None).await;
        env.wait_delivery(thread, id, "delivered").await;
        assert_ne!(listed(&env, engine).await["models_error"], json!(missing(name, setting)), "{engine}");
    }
}

#[tokio::test]
async fn a_missing_program_cannot_be_chosen() {
    let env = env_with_programs("nier-test-no-such-program").await;
    let thread = env.new_thread("job").await;
    for (engine, name, setting) in ENGINES {
        let (status, answer) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": engine}))).await;
        assert_eq!((status.as_u16(), answer["error"].as_str()), (400, Some(missing(name, setting).as_str())), "{engine}");
    }
}
