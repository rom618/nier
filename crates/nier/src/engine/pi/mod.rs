pub mod transcript;

use crate::engine::common::rt::{Feed, Workers};
use crate::engine::claude_code::tmux::{self, TmuxRunner};
use crate::engine::claude_code::transcript::Tailer;
use crate::engine::multi::run_id_of;
use crate::engine::{Access, Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, Key, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use transcript::{PiParser, session_dir, session_file};

pub const CAPABILITIES: &[&str] = &["session_id", "models", "effort", "steer", "jump", "first_message"];
const CONTEXT_EXTENSION: &str = include_str!("context.ts");
const PROMPT_FILE: &str = "prompt.md";
const READ_TOOLS: &str = "read,grep,find,ls";

#[derive(Clone, Debug)]
pub struct PiConfig {
    pub pi_bin: String,
    pub sessions_root: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub paste_delay: Duration,
    pub ready_wait: Duration,
    pub settle: Duration,
    pub stop_grace: Duration,
    pub handoff_wait: Duration,
    pub retry_wait: Duration,
    pub agent_dir: PathBuf,
}

impl PiConfig {
    pub fn new(pi_bin: String, sessions_root: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self {
            agent_dir: sessions_root.parent().unwrap_or(&sessions_root).to_path_buf(),
            pi_bin,
            sessions_root,
            nier_exe,
            socket,
            poll: Duration::from_millis(250),
            paste_delay: Duration::from_millis(120),
            ready_wait: Duration::from_secs(30),
            settle: Duration::from_secs(4),
            stop_grace: Duration::from_secs(8),
            handoff_wait: Duration::from_secs(180),
            retry_wait: Duration::from_secs(10),
        }
    }
}

struct Rt {
    session_id: String,
    feed: Feed,
}

pub struct PiEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: PiConfig,
    workers: Workers<Rt>,
}

pub fn mcp_config(existing: Option<&str>, nier_exe: &Path) -> Result<String, String> {
    let mut root: Value = match existing {
        Some(text) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object).ok_or_else(|| "is not a JSON object".to_string())?,
        None => json!({}),
    };
    if !root.get("mcpServers").is_some_and(Value::is_object) {
        root["mcpServers"] = json!({});
    }
    root["mcpServers"]["nier"] = json!({
        "command": nier_exe.to_string_lossy(),
        "args": ["mcp"],
        "env": {"NIER_WORKER_TOKEN": "${NIER_WORKER_TOKEN}", "NIER_SOCKET": "${NIER_SOCKET}"},
        "toolExposure": {"agent_*": "direct"}
    });
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

/// pi's own folder, which holds the person's `APPEND_SYSTEM.md`: `PI_CODING_AGENT_DIR`, else `~/.pi/agent`, wherever the sessions are.
pub fn agent_dir(set: Option<&str>, home: &Path) -> PathBuf {
    match set.filter(|s| !s.is_empty()) {
        None => home.join(".pi/agent"),
        Some("~") => home.to_path_buf(),
        Some(set) => set.strip_prefix("~/").map_or_else(|| set.into(), |rest| home.join(rest)),
    }
}

fn only_reads(access: Option<Access>) -> bool {
    access.is_some_and(|a| a != Access::Full)
}

/// `-e` adds the extension to the person's own; theirs keep loading. `access` is a sub-agent's.
pub fn pi_command(cfg: &PiConfig, session_id: &str, model: &str, effort: Option<&str>, extension: &Path, appended: &[PathBuf], access: Option<Access>) -> Vec<String> {
    // A reading sub-agent loads nothing of the folder it reads, which another agent may have written.
    let approve = if only_reads(access) { "--no-approve" } else { "--approve" };
    let mut cmd = vec![cfg.pi_bin.clone(), "--session-id".into(), session_id.into(), approve.into(), "-e".into(), extension.to_string_lossy().into_owned()];
    if access.is_some() {
        cmd.push("--no-mcp".into());
    }
    if only_reads(access) {
        cmd.extend(["--tools".to_string(), READ_TOOLS.to_string()]);
    }
    if !model.is_empty() {
        cmd.push("--model".into());
        cmd.push(model.into());
    }
    if let Some(e) = effort {
        cmd.push("--thinking".into());
        cmd.push(e.into());
    }
    for file in appended {
        cmd.extend(["--append-system-prompt".to_string(), file.to_string_lossy().into_owned()]);
    }
    cmd
}

/// pi takes the text of `file` as its first message: an Enter sent while it starts is lost, and tmux refuses a long command.
fn opened_with(command: Vec<String>, file: &Path) -> Vec<String> {
    let shell = ["sh", "-c", r#"exec "$@" -- "$(cat "$0")""#].map(String::from);
    shell.into_iter().chain([file.to_string_lossy().into_owned()]).chain(command).collect()
}

fn write_mcp(cwd: &Path, nier_exe: &Path) -> EngineResult<()> {
    let mcp_dir = cwd.join(".pi");
    std::fs::create_dir_all(&mcp_dir).map_err(|e| EngineError::Failed(format!(".pi dir: {e}")))?;
    let mcp_path = mcp_dir.join("mcp.json");
    let existing = match std::fs::read_to_string(&mcp_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(EngineError::Failed(format!("{}: {e}", mcp_path.display()))),
    };
    let config = mcp_config(existing.as_deref(), nier_exe).map_err(|e| EngineError::Failed(format!("{} {e}; Nier does not overwrite it, fix or remove it", mcp_path.display())))?;
    std::fs::write(&mcp_path, config).map_err(|e| EngineError::Failed(e.to_string()))
}

/// Where the line with this id starts in a session file.
fn line_start(file: &Path, id: &str) -> std::io::Result<Option<u64>> {
    let mut at = 0;
    for line in std::fs::read(file)?.split_inclusive(|b| *b == b'\n') {
        if serde_json::from_slice::<Value>(line).is_ok_and(|v| v["id"] == id) {
            return Ok(Some(at));
        }
        at += line.len() as u64;
    }
    Ok(None)
}

struct Launch {
    command: Vec<String>,
    env: Vec<(String, String)>,
    dir: PathBuf,
    session_id: String,
    /// The bytes of a resumed session's file, which hold the turns already told.
    told: u64,
}

fn new_session_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("os randomness");
    format!("nier{}", hex::encode(b))
}

impl PiEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: PiConfig) -> Self {
        Self { tmux, cfg, workers: Workers::default() }
    }

    fn rt(&self, h: &WorkerHandle) -> EngineResult<Arc<Rt>> {
        self.workers.get(h)
    }

    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, stdin).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    /// pi reads its `APPEND_SYSTEM.md` only when no `--append-system-prompt` is given, so it is named again before Nier's rules.
    fn appended(&self, spec: &WorkerSpec) -> EngineResult<Vec<PathBuf>> {
        let Some(rules) = spec.write_rules()? else { return Ok(Vec::new()) };
        let own = [spec.cwd.join(".pi"), self.cfg.agent_dir.clone()].into_iter().map(|dir| dir.join("APPEND_SYSTEM.md")).find(|file| file.exists());
        Ok(own.into_iter().chain([rules]).collect())
    }

    async fn paste(&self, name: &str, text: &str) -> EngineResult<()> {
        let text = tmux::without_keys(text);
        let buffer = format!("{name}-in");
        if !self.run(tmux::load_buffer(&buffer), Some(text.as_bytes().to_vec())).await?.success {
            return Err(EngineError::Failed("tmux load-buffer failed".into()));
        }
        if !self.run(tmux::paste_buffer(&buffer, name), None).await?.success {
            return Err(EngineError::Failed("tmux paste-buffer failed".into()));
        }
        tokio::time::sleep(self.cfg.paste_delay).await;
        self.run(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    /// A sub-agent has no MCP server, goes on in its own session and takes its first message as an argument.
    fn launch(&self, spec: &WorkerSpec) -> EngineResult<Launch> {
        let access = spec.limits.as_ref().map(|l| l.access);
        if access.is_none() {
            write_mcp(&spec.cwd, &self.cfg.nier_exe)?;
        }
        let failed = |file: &Path, e: std::io::Error| EngineError::Failed(format!("{}: {e}", file.display()));
        let extension = spec.settings_dir.join("context.ts");
        std::fs::create_dir_all(&spec.settings_dir).and_then(|()| std::fs::write(&extension, CONTEXT_EXTENSION)).map_err(|e| failed(&extension, e))?;
        let dir = session_dir(&self.cfg.sessions_root, &spec.cwd);
        let resumed = spec.resume.as_ref().filter(|_| access.is_some()).map(|r| r.session.clone());
        let told = match resumed.as_deref().and_then(|id| session_file(&dir, id)) {
            Some(file) => std::fs::metadata(&file).map_err(|e| failed(&file, e))?.len(),
            None => 0,
        };
        let session_id = resumed.unwrap_or_else(new_session_id);
        let mut env = spec.env.clone();
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.push(("NIER_EXE".into(), self.cfg.nier_exe.to_string_lossy().into_owned()));
        if only_reads(access) {
            let roots: Vec<&PathBuf> = std::iter::once(&spec.cwd).chain(&spec.extra_dirs).collect();
            let roots = serde_json::to_string(&roots).map_err(|e| EngineError::Failed(format!("the folders of the sub-agent: {e}")))?;
            env.push(("NIER_READ_ROOTS".into(), roots));
        }
        let mut command = pi_command(&self.cfg, &session_id, &spec.model, spec.effort.as_deref(), &extension, &self.appended(spec)?, access);
        if let Some(text) = spec.bootstrap.as_deref().filter(|_| access.is_some()) {
            let file = spec.settings_dir.join(PROMPT_FILE);
            crate::platform::files::write_private(&file, tmux::without_keys(text).as_bytes()).map_err(|e| failed(&file, e))?;
            command = opened_with(command, &file);
        }
        Ok(Launch { command, env, dir, session_id, told })
    }

    fn follow(&self, name: &str, session_id: String, dir: PathBuf, told: u64) -> WorkerHandle {
        let rt = Arc::new(Rt { session_id, feed: Feed::default() });
        self.workers.insert(name, rt.clone());
        self.spawn_tail(&rt, dir, told);
        WorkerHandle { name: name.to_string() }
    }

    fn spawn_tail(&self, rt: &Arc<Rt>, dir: PathBuf, told: u64) {
        let (tx, rx) = mpsc::channel(1024);
        rt.feed.set_rx(rx);
        let (poll, retry_wait, id) = (self.cfg.poll, self.cfg.retry_wait, rt.session_id.clone());
        let task = tokio::spawn(async move {
            let path = loop {
                if let Some(p) = session_file(&dir, &id) {
                    break p;
                }
                if tx.is_closed() {
                    return;
                }
                tokio::time::sleep(poll).await;
            };
            let mut tailer = Tailer::with_parser(path, PiParser::new());
            if told > 0 {
                if let Err(e) = tailer.skip_to(told) {
                    let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                }
                // A turn that what is skipped left waiting for a retry is over.
                tailer.settle();
            }
            let mut failing = false;
            let mut quiet_since = std::time::Instant::now();
            loop {
                match tailer.poll() {
                    Ok(mut events) => {
                        failing = false;
                        if !events.is_empty() {
                            quiet_since = std::time::Instant::now();
                        } else if quiet_since.elapsed() >= retry_wait {
                            events = tailer.settle();
                        }
                        for e in events {
                            if tx.send(e).await.is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        if !failing {
                            failing = true;
                            let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                        }
                    }
                }
                if tx.is_closed() {
                    return;
                }
                tokio::time::sleep(poll).await;
            }
        });
        rt.feed.set_task(task);
    }

    async fn stop_now(&self, h: &WorkerHandle) -> EngineResult<()> {
        self.kill(&h.name).await?;
        if let Some(rt) = self.workers.remove(&h.name)
            && let Some(t) = rt.feed.take_task()
        {
            t.abort();
        }
        Ok(())
    }
}

#[async_trait]
impl Engine for PiEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        let Launch { command, env, dir, session_id, told } = self.launch(&spec)?;
        let existed = dir.is_dir();
        let created = self.run(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        let waited = std::time::Instant::now();
        let ready = if existed {
            tokio::time::sleep(self.cfg.settle).await;
            self.alive(&handle).await
        } else {
            loop {
                if dir.is_dir() {
                    break true;
                }
                if waited.elapsed() >= self.cfg.ready_wait {
                    break false;
                }
                tokio::time::sleep(self.cfg.poll).await;
            }
        };
        if !ready {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::StartBlocked);
        }
        self.follow(&spec.name, session_id, dir, told);
        if let Some(text) = spec.bootstrap.as_deref().filter(|_| spec.limits.is_none())
            && let Err(e) = self.paste(&spec.name, text).await
        {
            let _ = self.stop_now(&handle).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let id = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        Ok(self.follow(name, id.to_string(), session_dir(&self.cfg.sessions_root, cwd), 0))
    }

    /// A sub-agent is read from the last line stored: the ends of the turns before it are not told again.
    async fn attach_from(&self, name: &str, cwd: &Path, session_id: Option<&str>, last_stored: Option<&str>) -> EngineResult<WorkerHandle> {
        let Some(last) = last_stored.filter(|_| run_id_of(name).is_some()) else { return self.attach(name, cwd, session_id).await };
        let id = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let dir = session_dir(&self.cfg.sessions_root, cwd);
        // An event's uuid is its line's id, after `usage:` or before a `:` and what it is.
        let line = last.strip_prefix("usage:").unwrap_or(last).split(':').next().unwrap_or(last);
        let found = session_file(&dir, id).map(|file| line_start(&file, line)).transpose().map_err(|e| EngineError::Failed(format!("{name}: its session file: {e}")))?;
        let from = found.flatten().ok_or_else(|| EngineError::Failed(format!("{name}: its session file does not hold the last line stored")))?;
        Ok(self.follow(name, id.to_string(), dir, from))
    }

    async fn send(&self, h: &WorkerHandle, text: &str) -> EngineResult<()> {
        self.rt(h)?;
        self.paste(&h.name, text).await
    }

    async fn events(&self, h: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(h)?.feed.take_events()
    }

    async fn request_handoff(&self, h: &WorkerHandle, path: &Path) -> EngineResult<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Failed(e.to_string()))?;
        }
        self.send(h, &handoff_prompt(path)).await?;
        let started = std::time::Instant::now();
        while started.elapsed() < self.cfg.handoff_wait {
            if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        Err(EngineError::HandoffMissing)
    }

    async fn press(&self, h: &WorkerHandle, key: Key) -> EngineResult<()> {
        self.rt(h)?;
        match key {
            Key::Escape => {
                self.run(tmux::press(&h.name, "Escape"), None).await?;
                Ok(())
            }
            Key::CtrlB => Err(EngineError::Failed("pi has no background commands".into())),
            Key::Enter => Err(EngineError::Failed("pi takes no bare Enter".into())),
            Key::PlanChoice(_) => Err(EngineError::Failed("pi has no plan dialog".into())),
            Key::ClearInput(_) => Err(EngineError::Failed("pi input is not cleared by key".into())),
        }
    }

    async fn stop(&self, h: &WorkerHandle) -> EngineResult<()> {
        if self.alive(h).await {
            let _ = self.paste(&h.name, "/quit").await;
            let started = std::time::Instant::now();
            while started.elapsed() < self.cfg.stop_grace && self.alive(h).await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        self.stop_now(h).await
    }

    async fn alive(&self, h: &WorkerHandle) -> bool {
        self.run(tmux::has_session(&h.name), None).await.map(|o| o.success).unwrap_or(false)
    }

    async fn session_id(&self, h: &WorkerHandle) -> Option<String> {
        self.rt(h).ok().map(|r| r.session_id.clone())
    }

    async fn live_names(&self) -> Vec<String> {
        match self.run(tmux::list_sessions(), None).await {
            Ok(o) if o.success => o.stdout.lines().filter(|l| l.starts_with("nier-")).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        let _ = self.run(tmux::kill_session(name), None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_persons_pi_folder_is_the_one_pi_reads() {
        let home = Path::new("/home/jo");
        assert_eq!(agent_dir(None, home), Path::new("/home/jo/.pi/agent"));
        assert_eq!(agent_dir(Some(""), home), Path::new("/home/jo/.pi/agent"));
        assert_eq!(agent_dir(Some("~/work/pi"), home), Path::new("/home/jo/work/pi"));
        assert_eq!(agent_dir(Some("~"), home), home);
        assert_eq!(agent_dir(Some("/srv/pi"), home), Path::new("/srv/pi"));
    }

    #[test]
    fn mcp_config_adds_nier_and_keeps_other_servers() {
        let existing = r#"{"mcpServers": {"docs": {"url": "https://x"}}, "other": 1}"#;
        let out: Value = serde_json::from_str(&mcp_config(Some(existing), Path::new("/bin/nier")).unwrap()).unwrap();
        assert_eq!(out["mcpServers"]["docs"]["url"], "https://x");
        assert_eq!(out["other"], 1);
        assert_eq!(out["mcpServers"]["nier"]["command"], "/bin/nier");
        assert_eq!(out["mcpServers"]["nier"]["toolExposure"], json!({"agent_*": "direct"}));
        assert_eq!(out["mcpServers"]["nier"]["env"]["NIER_WORKER_TOKEN"], "${NIER_WORKER_TOKEN}");
        let fresh: Value = serde_json::from_str(&mcp_config(None, Path::new("/bin/nier")).unwrap()).unwrap();
        assert!(fresh["mcpServers"]["nier"].is_object());
        assert!(mcp_config(Some("not json"), Path::new("/bin/nier")).is_err());
        assert!(mcp_config(Some("[1]"), Path::new("/bin/nier")).is_err());
    }

    #[test]
    fn command_has_session_id_approve_and_optional_model() {
        let cfg = PiConfig::new("pi".into(), "/s".into(), "/n".into(), "/sock".into());
        let file = Path::new("/w/context.ts");
        assert_eq!(pi_command(&cfg, "nier1", "", None, file, &[], None), ["pi", "--session-id", "nier1", "--approve", "-e", "/w/context.ts"]);
        assert_eq!(pi_command(&cfg, "nier1", "ccflare-codex/astra", Some("high"), file, &[], None), ["pi", "--session-id", "nier1", "--approve", "-e", "/w/context.ts", "--model", "ccflare-codex/astra", "--thinking", "high"]);
        assert_eq!(new_session_id().len(), 20);
    }

    #[test]
    fn a_reading_sub_agent_has_four_tools_and_a_full_one_every_tool_without_mcp() {
        let cfg = PiConfig::new("pi".into(), "/s".into(), "/n".into(), "/sock".into());
        let command = |access| pi_command(&cfg, "nier1", "m", None, Path::new("/w/context.ts"), &[], access);
        assert_eq!(command(Some(Access::Read)), ["pi", "--session-id", "nier1", "--no-approve", "-e", "/w/context.ts", "--no-mcp", "--tools", "read,grep,find,ls", "--model", "m"]);
        assert_eq!(command(Some(Access::Full)), ["pi", "--session-id", "nier1", "--approve", "-e", "/w/context.ts", "--no-mcp", "--model", "m"]);
    }
}
