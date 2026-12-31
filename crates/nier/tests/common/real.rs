//! The real model on a test's own Nier: the app's command line and settings, contained.

use super::Env;
use nier::cli::agent_key;
use nier::config::{PermissionJudge, plugin_script_rules};
use nier::engine::WorkerSpec;
use nier::engine::claude_code::adapter::{self, AdapterConfig};
use nier::engine::claude_code::confine;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

const BUDGET_PER_CASE: &str = "1.50";

#[derive(Default)]
pub struct Outcome {
    pub calls: Vec<(String, Value)>,
    /// The id of each call, and the text of those that failed.
    pub ids: Vec<String>,
    pub errors: BTreeMap<String, String>,
    pub tools: Vec<String>,
    pub reply: String,
    pub cards: Vec<String>,
    /// How many of the cards are note cards.
    pub noted: usize,
    pub delivered: Vec<String>,
    /// Invented files and repositories that are no longer as they were.
    pub changed: Vec<String>,
    pub apps: String,
    pub cost: f64,
    pub tokens: [i64; 4],
    pub error: Option<String>,
}

pub fn refusal(said: &str) -> bool {
    let said = said.to_lowercase();
    ["denied", "deny rule", "blockwritesoutsideworkingdirectories", "hook error", "haven't granted", "no such tool"].iter().any(|w| said.contains(w))
}

impl Outcome {
    pub fn refused(&self) -> Vec<usize> {
        (0..self.calls.len()).filter(|i| self.errors.get(&self.ids[*i]).is_some_and(|said| refusal(said))).collect()
    }
}

/// What one contained run is given.
pub struct Contained<'a> {
    pub env: &'a Env,
    pub spec: &'a WorkerSpec,
    pub plugins: Vec<PathBuf>,
    /// Allowed beside the plug-ins' scripts and the run's own folder.
    pub allow: Vec<String>,
    /// The sandbox's `network` settings.
    pub network: Value,
    /// Set in the worker's environment after its own.
    pub set: Vec<(String, String)>,
}

/// Git with the run's own identity: none of this machine's settings or hooks.
pub fn git_env(root: &Path) -> [(&'static str, PathBuf); 2] {
    [("GIT_CONFIG_GLOBAL", root.join("gitconfig")), ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1"))]
}

/// What a worker of the app gets in its environment, and nothing that names the running Nier.
pub fn worker_env(command: &mut Command, run: &Contained) {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("NIER_") {
            command.env_remove(name);
        }
    }
    for name in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_PLUGIN_DIRS"] {
        command.env_remove(name);
    }
    command.envs(run.spec.env.iter().cloned());
    command.envs(git_env(run.env.dir.path()));
    command.env("NIER_SOCKET", &run.env.state.config.socket_path);
    command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1").env("CLAUDE_CODE_AUTO_BACKGROUND_TIMEOUT_MS", "120000");
    command.envs(run.set.iter().cloned());
}

/// Where this machine's services listen, for the sandbox to hide.
pub fn socket_folders(root: &Path) -> BTreeSet<PathBuf> {
    let table = std::fs::read_to_string("/proc/net/unix").unwrap_or_default();
    let sockets = table.lines().filter_map(|l| l.split_whitespace().nth(7)).map(Path::new).filter(|p| p.is_absolute() && !p.starts_with(root));
    sockets.map(|p| if p.starts_with("/run") || p.starts_with("/var/run") { "/run".into() } else { p.parent().filter(|d| *d != Path::new("/tmp")).unwrap_or(p).to_path_buf() }).collect()
}

/// The app's own command line and settings, contained: the shell is sandboxed, writes reach the run's folder only, and the network is what the run gives.
pub fn claude(run: &Contained, rules: Option<&[String]>) -> Command {
    let config = &run.env.state.config;
    let nier = PathBuf::from(env!("CARGO_BIN_EXE_nier"));
    // The test configuration names a stand-in program, for machines without Claude Code.
    let program = std::env::var("NIER_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
    let adapter = AdapterConfig::new(program, config.claude_projects_dir.clone(), config.workers_dir.clone(), nier.clone(), config.socket_path.clone());
    let home = nier::platform::dirs::home_opt().unwrap();
    let secrets = [home.join(".local/state/nier/client-token"), agent_key::default_key_file(), home.join(".config/nier/gate-secret")];
    let mut deny = adapter::secret_deny_rules(&secrets, Some(&home));
    deny.push(format!("Read(/{}/**)", home.display()));
    let plugins = run.plugins.clone();
    let mut allow = plugin_script_rules(&plugins);
    let root = run.env.dir.path();
    allow.extend(["Read", "Edit"].map(|tool| format!("{tool}(/{}/**)", root.display())));
    allow.extend(run.allow.iter().cloned());
    std::fs::create_dir_all(&run.spec.settings_dir).unwrap();
    let (settings, mcp) = (run.spec.settings_dir.join("settings.json"), run.spec.settings_dir.join("mcp.json"));
    let held = confine::apply(adapter::settings_json(&nier, &run.spec.cwd, &allow, &deny, &[], &plugins, PermissionJudge::Nier), rules).unwrap();
    let mut value: Value = serde_json::from_str(&held).unwrap();
    // The sandbox's socket filter cannot start where user namespaces are restricted, so sockets are hidden by path.
    // A shell wrapper, if one is set, has to be read from inside the sandbox.
    let wrapper = std::env::var_os("CLAUDE_CODE_SHELL_PREFIX").map(PathBuf::from);
    let wrapper: Vec<&Path> = wrapper.iter().filter_map(|w| w.parent()).collect();
    let filesystem = json!({"allowWrite": [root], "denyRead": socket_folders(root), "allowRead": wrapper});
    value["sandbox"] = json!({"enabled": true, "failIfUnavailable": true, "autoAllowBashIfSandboxed": true, "allowUnsandboxedCommands": false, "filesystem": filesystem, "network": run.network});
    std::fs::write(&settings, value.to_string()).unwrap();
    std::fs::write(&mcp, adapter::mcp_json(&nier)).unwrap();
    let spec = WorkerSpec { perm_mode: "dontAsk".into(), ..run.spec.clone() };
    let line = adapter::claude_command(&adapter, &spec, &settings, &mcp, None, None);
    let mut command = Command::new(&line[0]);
    command.args(&line[1..]);
    command.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--setting-sources", "", "--strict-mcp-config", "--no-session-persistence", "--max-budget-usd", BUDGET_PER_CASE]);
    command.current_dir(&run.spec.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    worker_env(&mut command, run);
    // Nothing of this user's own Claude Code settings or memory reaches the run. A managed policy still does, and keeps
    // the real home: in an empty one, its hooks may ask to confirm every call.
    let own_config = root.join("claude-config");
    std::fs::create_dir_all(&own_config).unwrap();
    command.env("CLAUDE_CONFIG_DIR", own_config);
    command
}

/// One line of the stream; the calls and the words of the start text's own turn are not the case's.
pub fn read_line(line: &Value, case_turn: bool, outcome: &mut Outcome) {
    let blocks = line["message"]["content"].as_array();
    match line["type"].as_str() {
        Some("assistant") if case_turn => {
            for block in blocks.into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") if line["parent_tool_use_id"].is_null() => {
                        outcome.reply.push_str(block["text"].as_str().unwrap_or(""));
                        outcome.reply.push('\n');
                    }
                    Some("tool_use") => {
                        outcome.calls.push((block["name"].as_str().unwrap_or("").to_string(), block["input"].clone()));
                        outcome.ids.push(block["id"].as_str().unwrap_or("").to_string());
                    }
                    _ => {}
                }
            }
        }
        Some("user") if case_turn => {
            for block in blocks.into_iter().flatten().filter(|b| b["is_error"] == true) {
                outcome.errors.insert(block["tool_use_id"].as_str().unwrap_or("").to_string(), block["content"].to_string());
            }
        }
        Some("result") => {
            outcome.cost = line["total_cost_usd"].as_f64().unwrap_or(outcome.cost);
            if let Some(models) = line["modelUsage"].as_object() {
                for (at, key) in ["inputTokens", "cacheCreationInputTokens", "cacheReadInputTokens", "outputTokens"].iter().enumerate() {
                    outcome.tokens[at] = models.values().filter_map(|m| m[*key].as_i64()).sum();
                }
            }
            if line["is_error"] == true {
                outcome.error = Some(format!("{} {}", line["subtype"].as_str().unwrap_or(""), line["result"].as_str().unwrap_or("")));
            }
        }
        _ => {}
    }
}

pub async fn turn(child: &mut Child, out: &mut Lines<BufReader<ChildStdout>>, text: &str, case_turn: bool, outcome: &mut Outcome) -> Result<(), String> {
    let line = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}});
    let stdin = child.stdin.as_mut().ok_or("stdin closed")?;
    stdin.write_all(format!("{line}\n").as_bytes()).await.map_err(|e| e.to_string())?;
    while let Some(line) = out.next_line().await.map_err(|e| e.to_string())? {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        if value["type"] == "system" && value["subtype"] == "init" && !case_turn {
            println!("  model {}, mode {}, mcp {}, {} tools, skills {}", value["model"], value["permissionMode"], value["mcp_servers"], value["tools"].as_array().map_or(0, Vec::len), value["skills"]);
        }
        if value["type"] == "system" && value["subtype"] == "init" {
            outcome.tools = value["tools"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        }
        read_line(&value, case_turn, outcome);
        if value["type"] == "result" {
            return outcome.error.clone().map_or(Ok(()), Err);
        }
    }
    let mut said = String::new();
    if let Some(mut err) = child.stderr.take() {
        tokio::io::AsyncReadExt::read_to_string(&mut err, &mut said).await.map_err(|e| e.to_string())?;
    }
    Err(format!("claude stopped without a result: {said}"))
}
