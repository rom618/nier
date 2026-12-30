//! Asks an installed engine for its models and account, without any model call.

use super::family_of;
use crate::engine::codex::PROFILE;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const LIMIT: Duration = Duration::from_secs(30);
const CODEX_ARGS: &[&str] = &["app-server", "--listen", "stdio://"];
const CLAUDE_ARGS: &[&str] = &["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--strict-mcp-config", "--tools", ""];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Ready,
    NotInstalled,
    SignedOut { how: String },
    Unknown { why: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
}

/// The state, the models, and whether the engine only runs with `full` access here.
pub type Probe = Result<(EngineState, Vec<Found>, bool), String>;

struct Talk {
    child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Talk {
    fn start(bin: &str, args: &[&str]) -> std::io::Result<Self> {
        let mut child = Command::new(bin).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::Error::other("the engine gave no pipe")) };
        Ok(Self { child, input, output: BufReader::new(output).lines() })
    }

    async fn say(&mut self, message: Value) -> Result<(), String> {
        self.input.write_all(format!("{message}\n").as_bytes()).await.map_err(|e| format!("could not write to the engine: {e}"))
    }

    /// The next line the caller wants; hooks and notifications are passed over.
    async fn hear(&mut self, wanted: impl Fn(&Value) -> bool) -> Result<Value, String> {
        loop {
            let line = self.output.next_line().await.map_err(|e| format!("could not read the engine: {e}"))?;
            let line = line.ok_or("the engine stopped without answering")?;
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && wanted(&message)
            {
                return Ok(message);
            }
        }
    }

    async fn ask(&mut self, id: i64, method: &str, params: Value) -> Result<Value, String> {
        self.say(json!({"id": id, "method": method, "params": params})).await?;
        let answer = self.hear(|m| m.get("method").is_none() && m["id"] == id).await?;
        match answer.get("error") {
            Some(error) => Err(format!("codex refused {method}: {}", error["message"].as_str().unwrap_or(""))),
            None => Ok(answer),
        }
    }

    async fn end(mut self) {
        if let Err(e) = self.child.kill().await {
            tracing::warn!(error = %e, "an engine probe did not stop");
        }
    }
}

fn not_started(bin: &str, error: std::io::Error) -> Probe {
    if error.kind() == std::io::ErrorKind::NotFound {
        return Ok((EngineState::NotInstalled, Vec::new(), false));
    }
    Err(format!("`{bin}` did not start: {error}"))
}

fn late(bin: &str, limit: Duration) -> String {
    format!("`{bin}` took over {} s to list its models", limit.as_secs())
}

fn texts(list: &Value, of: impl Fn(&Value) -> Option<&str>) -> Vec<String> {
    list.as_array().into_iter().flatten().filter_map(of).map(String::from).collect()
}

/// One page of `model/list`, hidden models left out.
pub fn parse_codex_models(answer: &Value) -> Result<Vec<Found>, String> {
    let data = answer.pointer("/result/data").and_then(Value::as_array).ok_or("codex answered model/list without a list")?;
    data.iter()
        .filter(|m| m["hidden"] != true)
        .map(|m| {
            let id = m["model"].as_str().ok_or("a codex model has no id")?;
            let label = m["displayName"].as_str().unwrap_or(id);
            Ok(Found { id: id.into(), label: label.into(), efforts: texts(&m["supportedReasoningEfforts"], |e| e["reasoningEffort"].as_str()) })
        })
        .collect()
}

async fn codex_hello(talk: &mut Talk) -> Result<(), String> {
    let info = json!({"name": "nier", "title": "Nier", "version": env!("CARGO_PKG_VERSION")});
    talk.ask(1, "initialize", json!({"clientInfo": info})).await?;
    talk.say(json!({"method": "initialized"})).await
}

/// Whether the administrator's requirements would replace the profile a limited sub-agent takes.
async fn codex_full_only(talk: &mut Talk) -> bool {
    match talk.ask(100, "configRequirements/read", json!({})).await {
        Ok(answer) => answer.pointer("/result/requirements/allowedPermissionProfiles").and_then(Value::as_object).is_some_and(|allowed| allowed.get(PROFILE) != Some(&Value::Bool(true))),
        // The start itself still refuses a profile that was replaced.
        Err(why) => {
            tracing::warn!(error = why, "codex did not give its requirements");
            false
        }
    }
}

async fn codex_talk(talk: &mut Talk) -> Probe {
    codex_hello(talk).await?;
    let account = talk.ask(2, "account/read", json!({"refreshToken": false})).await?;
    if account["result"]["account"].is_null() && account["result"]["requiresOpenaiAuth"] == true {
        return Ok((EngineState::SignedOut { how: "codex login".into() }, Vec::new(), false));
    }
    let mut found = Vec::new();
    let mut params = json!({});
    for id in 3.. {
        let page = talk.ask(id, "model/list", params).await?;
        found.extend(parse_codex_models(&page)?);
        let Some(cursor) = page["result"]["nextCursor"].as_str() else { break };
        params = json!({"cursor": cursor});
    }
    if found.is_empty() {
        return Err("codex listed no models".into());
    }
    Ok((EngineState::Ready, found, codex_full_only(talk).await))
}

pub async fn codex(bin: &str) -> Probe {
    codex_within(bin, LIMIT).await
}

pub async fn codex_within(bin: &str, limit: Duration) -> Probe {
    let mut talk = match Talk::start(bin, CODEX_ARGS) {
        Ok(talk) => talk,
        Err(e) => return not_started(bin, e),
    };
    let answer = tokio::time::timeout(limit, codex_talk(&mut talk)).await;
    talk.end().await;
    answer.unwrap_or_else(|_| Err(late(bin, limit)))
}

/// The person's `developer_instructions` as Codex resolves them for `cwd`.
pub async fn codex_instructions(bin: &str, cwd: &Path, limit: Duration) -> Result<Option<String>, String> {
    let mut talk = Talk::start(bin, CODEX_ARGS).map_err(|e| format!("`{bin}` did not start: {e}"))?;
    let asked = async {
        codex_hello(&mut talk).await?;
        talk.ask(2, "config/read", json!({"cwd": cwd.to_string_lossy()})).await
    };
    let answer = tokio::time::timeout(limit, asked).await;
    talk.end().await;
    let answer = answer.map_err(|_| format!("`{bin}` took over {} s to answer", limit.as_secs()))??;
    let config = answer.pointer("/result/config").ok_or("codex answered without a config")?;
    Ok(config["developer_instructions"].as_str().map(String::from))
}

/// The Claude models only: the list also holds `default` and the models of other vendors added on the computer.
fn claude_list(answer: &Value) -> Result<Vec<Found>, String> {
    let models = answer.pointer("/response/response/models").and_then(Value::as_array).ok_or("claude answered without a model list")?;
    let claude = |name: &Value| name.as_str().is_some_and(|n| family_of(n) == "claude");
    let found: Vec<Found> = models
        .iter()
        .filter(|m| claude(&m["value"]) && claude(&m["resolvedModel"]))
        .filter_map(|m| {
            let id = m["value"].as_str()?;
            let label = m["displayName"].as_str().unwrap_or(id);
            Some(Found { id: id.into(), label: label.into(), efforts: texts(&m["supportedEffortLevels"], Value::as_str) })
        })
        .collect();
    if found.is_empty() {
        return Err("claude listed no Claude model".into());
    }
    Ok(found)
}

async fn claude_talk(talk: &mut Talk) -> Result<Vec<Found>, String> {
    talk.say(json!({"type": "control_request", "request_id": "1", "request": {"subtype": "initialize"}})).await?;
    let answer = talk.hear(|m| m["type"] == "control_response" && m["response"]["request_id"] == "1").await?;
    if answer["response"]["subtype"] != "success" {
        return Err(format!("claude refused initialize: {}", answer["response"]["error"].as_str().unwrap_or("")));
    }
    claude_list(&answer)
}

/// `claude auth status` prints the account too: only `loggedIn` is read.
async fn claude_state(bin: &str) -> EngineState {
    let run = Command::new(bin).args(["auth", "status"]).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output().await;
    let logged_in = run.ok().and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok()).and_then(|v| v["loggedIn"].as_bool());
    match logged_in {
        Some(true) => EngineState::Ready,
        Some(false) => EngineState::SignedOut { how: "claude auth login".into() },
        None => EngineState::Unknown { why: "`claude auth status` gave no answer Nier can read".into() },
    }
}

pub async fn claude(bin: &str) -> Probe {
    claude_within(bin, LIMIT).await
}

pub async fn claude_within(bin: &str, limit: Duration) -> Probe {
    let mut talk = match Talk::start(bin, CLAUDE_ARGS) {
        Ok(talk) => talk,
        Err(e) => return not_started(bin, e),
    };
    let both = async { tokio::join!(claude_talk(&mut talk), claude_state(bin)) };
    let answer = tokio::time::timeout(limit, both).await;
    talk.end().await;
    let (found, state) = answer.map_err(|_| late(bin, limit))?;
    Ok((state, found?, false))
}
