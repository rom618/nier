use crate::engine::common::fifo::Fifo;
use crate::engine::common::jsonrpc::{ERR_LOG_TAIL, FOLLOWED, INITIALIZE_ID, START_ID, first_id};
use crate::engine::common::rt::{Feed, Workers};
use crate::util::sync::lock;
use super::{instructions, limits};
use super::wire::{self, Link};
use crate::engine::claude_code::tmux::{self, TmuxRunner, shell_quote};
use crate::engine::claude_code::transcript::Tailer;
use crate::engine::{Applied, Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, Key, Limits, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const CAPABILITIES: &[&str] = &["session_id", "resume", "compact", "models", "effort", "steer"];

pub const NAME_PREFIX: &str = "nier-codex-";

const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Clone, Debug)]
pub struct CodexConfig {
    pub codex_bin: String,
    pub workers_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub ready_wait: Duration,
    pub handoff_wait: Duration,
}

impl CodexConfig {
    pub fn new(codex_bin: String, workers_dir: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self { codex_bin, workers_dir, nier_exe, socket, poll: Duration::from_millis(250), ready_wait: Duration::from_secs(30), handoff_wait: Duration::from_secs(180) }
    }
}

struct Rt {
    session_id: String,
    model: String,
    effort: Option<String>,
    link: Link,
    fifo: Arc<Fifo>,
    next_id: AtomicI64,
    feed: Feed,
    followed: PathBuf,
    applied: Mutex<Option<Applied>>,
}

pub struct CodexEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: CodexConfig,
    workers: Workers<Rt>,
}

const INJECT_ID: i64 = START_ID + 1;

fn toml_string(s: &str) -> String {
    serde_json::to_string(s).expect("a string is JSON")
}

pub fn server_script(cfg: &CodexConfig, dir: &Path, limited: Option<(&Limits, &Path)>) -> String {
    let fifo = shell_quote(&dir.join("in").to_string_lossy());
    let out = shell_quote(&dir.join("out.jsonl").to_string_lossy());
    let err = shell_quote(&dir.join("err.log").to_string_lossy());
    let settings = match limited {
        Some((limits, cwd)) => limits::settings(limits, cwd),
        None => vec![
            format!("mcp_servers.nier.command={}", toml_string(&cfg.nier_exe.to_string_lossy())),
            "mcp_servers.nier.args=[\"mcp\"]".into(),
            "mcp_servers.nier.env_vars=[\"NIER_WORKER_TOKEN\",\"NIER_AGENT_KEY\",\"NIER_SOCKET\"]".into(),
        ],
    };
    let settings: String = settings.iter().map(|s| format!(" -c {}", shell_quote(s))).collect();
    format!("mkfifo {fifo} && exec 3<>{fifo} && exec 4>&2 && exec {} app-server --listen stdio://{settings} <&3 >>{out} 2>>{err}", shell_quote(&cfg.codex_bin))
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"id": id, "method": method, "params": params})
}

fn thread_params(spec: &WorkerSpec, rules: Option<&str>) -> Value {
    let mut params = json!({"cwd": spec.cwd.to_string_lossy(), "approvalPolicy": "never"});
    if limits::profiled(spec.limits.as_ref()) {
        params["permissions"] = json!(limits::PROFILE);
    } else {
        params["sandbox"] = json!("danger-full-access");
    }
    if !spec.model.is_empty() {
        params["model"] = json!(spec.model);
    }
    if let Some(rules) = rules {
        params["developerInstructions"] = json!(rules);
    }
    params
}

/// Why the answer to `thread/start` or `thread/resume` does not start the worker.
fn refusal(asked: &Value, response: &Value, profiled: bool, managed: bool) -> Option<EngineError> {
    if let Some(error) = response.get("error") {
        let method = asked["method"].as_str().unwrap_or("thread/start");
        let message = format!("codex refused {method}: {}", error.get("message").and_then(Value::as_str).unwrap_or(""));
        return Some(if wire::signed_out(&message) { EngineError::SignedOut(message) } else { EngineError::Failed(message) });
    }
    // Managed rules put their own profile in place of a refused one and only warn.
    let applied = response.pointer("/result/activePermissionProfile/id").and_then(Value::as_str).unwrap_or("none");
    if profiled && applied != limits::PROFILE {
        return Some(EngineError::NoSandbox(format!("Codex applied the permission profile `{applied}` in place of the one asked")));
    }
    (managed && applied_of(response, profiled).managed_profile.is_none()).then(|| EngineError::NoSandbox("Codex did not apply its managed profile".into()))
}

/// The permission profile and the network Codex says the thread has.
fn applied_of(response: &Value, profiled: bool) -> Applied {
    let asked = if profiled { limits::PROFILE } else { ":danger-full-access" };
    let profile = response.pointer("/result/activePermissionProfile/id").and_then(Value::as_str);
    Applied { managed_profile: profile.filter(|p| *p != asked).map(String::from), network: response.pointer("/result/sandbox/networkAccess").and_then(Value::as_bool) }
}

fn text_input(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

fn error_response(id: &Value, method: &str) -> Value {
    json!({"id": id, "error": {"code": METHOD_NOT_FOUND, "message": format!("Nier runs Codex in Auto and does not answer {method}")}})
}

impl CodexEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: CodexConfig) -> Self {
        Self { tmux, cfg, workers: Workers::default() }
    }

    fn rt(&self, h: &WorkerHandle) -> EngineResult<Arc<Rt>> {
        self.workers.get(h)
    }

    async fn run(&self, args: Vec<String>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, None).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    fn new_rt(&self, session_id: String, model: String, effort: Option<String>, dir: &Path) -> Arc<Rt> {
        Arc::new(Rt {
            session_id,
            model,
            effort,
            link: Link::default(),
            fifo: Arc::new(Fifo::new("codex", dir.join("in"))),
            next_id: AtomicI64::new(first_id()),
            feed: Feed::default(),
            followed: dir.join(FOLLOWED),
            applied: Mutex::new(None),
        })
    }

    async fn call(&self, rt: &Rt, method: &'static str, params: Value) -> EngineResult<()> {
        let id = rt.next_id.fetch_add(1, Ordering::SeqCst);
        lock(&rt.link.methods).insert(id, method);
        let sent = rt.fifo.write(&request(id, method, params)).await;
        if sent.is_err() {
            lock(&rt.link.methods).remove(&id);
        }
        sent
    }

    fn spawn_tail(&self, rt: &Arc<Rt>, name: &str, dir: &Path, skip: u64) {
        let (tx, rx) = mpsc::channel(1024);
        rt.feed.set_rx(rx);
        let (poll, fifo, link) = (self.cfg.poll, rt.fifo.clone(), rt.link.clone());
        let mut tailer = Tailer::with_parser(dir.join("out.jsonl"), wire::Parser::new(rt.session_id.clone(), name.to_string(), link.clone()));
        let task = tokio::spawn(async move {
            let mut failing = false;
            if skip > 0 {
                if let Err(e) = tailer.skip_to(skip) {
                    let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                }
                lock(&link.requests).clear();
            }
            loop {
                match tailer.poll() {
                    Ok(events) => {
                        failing = false;
                        let any = !events.is_empty();
                        for e in events {
                            if tx.send(e).await.is_err() {
                                return;
                            }
                        }
                        if any && tx.send(EngineEvent::new(None, EngineEventKind::Followed { offset: tailer.consumed() })).await.is_err() {
                            return;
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
                let pending = std::mem::take(&mut *lock(&link.requests));
                for (id, method) in pending {
                    if let Err(e) = fifo.write(&error_response(&id, &method)).await
                        && tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: format!("could not answer {method}: {e}") })).await.is_err()
                    {
                        return;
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

    async fn blocked(&self, name: &str, dir: &Path) -> EngineError {
        let _ = self.kill(name).await;
        let log = std::fs::read_to_string(dir.join("err.log")).unwrap_or_default();
        let log = log.trim();
        if log.is_empty() {
            return EngineError::StartBlocked;
        }
        let tail: String = log.chars().rev().take(ERR_LOG_TAIL).collect::<Vec<_>>().into_iter().rev().collect();
        EngineError::Failed(format!("codex app-server did not start: {tail}"))
    }

    async fn wait_for_input(&self, name: &str, dir: &Path, deadline: Instant) -> EngineResult<Arc<Fifo>> {
        let fifo = Arc::new(Fifo::new("codex", dir.join("in")));
        loop {
            if fifo.path().exists() && fifo.open().is_ok() {
                return Ok(fifo);
            }
            if Instant::now() >= deadline {
                return Err(self.blocked(name, dir).await);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
    }

    async fn wait_for_response(&self, name: &str, dir: &Path, id: i64, deadline: Instant) -> EngineResult<Value> {
        let out = dir.join("out.jsonl");
        loop {
            let content = std::fs::read(&out).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            for line in content.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                if v.get("method").is_none() && v.get("id").and_then(Value::as_i64) == Some(id) {
                    return Ok(v);
                }
            }
            if Instant::now() >= deadline || !self.alive_name(name).await {
                return Err(self.blocked(name, dir).await);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
    }

    /// Adds `rules` to a resumed thread whose history does not end with them.
    async fn restate(&self, name: &str, dir: &Path, fifo: &Fifo, resumed: &Value, rules: &str, deadline: Instant) -> EngineResult<()> {
        let thread = &resumed["result"]["thread"];
        let history = match thread["path"].as_str() {
            Some(path) => std::fs::read_to_string(path).map_err(|e| EngineError::Failed(format!("{path}: {e}")))?,
            None => String::new(),
        };
        if instructions::holds(&history, rules) {
            return Ok(());
        }
        fifo.write(&request(INJECT_ID, "thread/inject_items", json!({"threadId": thread["id"], "items": [instructions::item(rules)]}))).await?;
        let response = self.wait_for_response(name, dir, INJECT_ID, deadline).await?;
        if let Some(error) = response.get("error") {
            let _ = self.kill(name).await;
            return Err(EngineError::Failed(format!("codex refused thread/inject_items: {}", error["message"].as_str().unwrap_or(""))));
        }
        Ok(())
    }

    async fn alive_name(&self, name: &str) -> bool {
        self.run(tmux::has_session(name)).await.map(|o| o.success).unwrap_or(false)
    }

    async fn stop_now(&self, name: &str) -> EngineResult<()> {
        self.kill(name).await?;
        if let Some(rt) = self.workers.remove(name)
            && let Some(t) = rt.feed.take_task()
        {
            t.abort();
        }
        Ok(())
    }
}

#[async_trait]
impl Engine for CodexEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        let dir = spec.settings_dir.clone();
        std::fs::create_dir_all(&dir).map_err(|e| EngineError::Failed(format!("{}: {e}", dir.display())))?;
        for file in ["in", "out.jsonl", "err.log", FOLLOWED] {
            match std::fs::remove_file(dir.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(EngineError::Failed(format!("{}: {e}", dir.join(file).display()))),
            }
        }
        let rules = instructions::of(&self.cfg, &spec).await?;
        let mut env = spec.env.clone();
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        let command = ["sh".to_string(), "-c".to_string(), server_script(&self.cfg, &dir, spec.limits.as_ref().map(|l| (l, spec.cwd.as_path())))];
        if !self.run(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &command)).await?.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let deadline = Instant::now() + self.cfg.ready_wait;
        let fifo = self.wait_for_input(&spec.name, &dir, deadline).await?;
        let info = json!({"name": "nier", "title": "Nier", "version": env!("CARGO_PKG_VERSION")});
        let mut capabilities = json!({"optOutNotificationMethods": wire::OPT_OUT});
        let profiled = limits::profiled(spec.limits.as_ref());
        if profiled {
            capabilities["experimentalApi"] = json!(true);
        }
        fifo.write(&request(INITIALIZE_ID, "initialize", json!({"clientInfo": info, "capabilities": capabilities}))).await?;
        fifo.write(&json!({"method": "initialized"})).await?;
        let first = match &spec.resume {
            Some(r) => request(START_ID, "thread/resume", {
                let mut p = thread_params(&spec, rules.as_deref());
                p["threadId"] = json!(r.session);
                p
            }),
            None => {
                let mut p = thread_params(&spec, rules.as_deref());
                p["ephemeral"] = json!(false);
                request(START_ID, "thread/start", p)
            }
        };
        fifo.write(&first).await?;
        let response = self.wait_for_response(&spec.name, &dir, START_ID, deadline).await?;
        if let Some(refused) = refusal(&first, &response, profiled, spec.limits.as_ref().is_some_and(|l| l.managed)) {
            let _ = self.kill(&spec.name).await;
            return Err(refused);
        }
        let Some(session) = response.pointer("/result/thread/id").and_then(Value::as_str) else {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::Failed("codex answered thread/start without a thread id".into()));
        };
        if spec.resume.is_some()
            && let Some(rules) = &rules
        {
            self.restate(&spec.name, &dir, &fifo, &response, rules, deadline).await?;
        }
        let rt = self.new_rt(session.to_string(), spec.model.clone(), spec.effort.clone(), &dir);
        *lock(&rt.applied) = Some(applied_of(&response, profiled));
        self.workers.insert(&spec.name, rt.clone());
        self.spawn_tail(&rt, &spec.name, &dir, 0);
        self.call(&rt, wire::ACCOUNT_READ, json!({})).await?;
        self.call(&rt, wire::LIMITS_READ, json!({"excludeResetCreditDetails": true})).await?;
        let handle = WorkerHandle { name: spec.name.clone() };
        if let Some(text) = &spec.bootstrap
            && let Err(e) = self.send(&handle, text).await
        {
            let _ = self.stop_now(&spec.name).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, _cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let id = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let worker = name.strip_prefix(NAME_PREFIX).ok_or_else(|| EngineError::Failed(format!("{name} is not a codex worker name")))?;
        let dir = self.cfg.workers_dir.join(worker);
        let rt = self.new_rt(id.to_string(), String::new(), None, &dir);
        self.workers.insert(name, rt.clone());
        let skip = std::fs::read_to_string(dir.join(FOLLOWED)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        self.spawn_tail(&rt, name, &dir, skip);
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn followed(&self, h: &WorkerHandle, offset: u64) {
        let Ok(rt) = self.rt(h) else { return };
        if let Err(e) = std::fs::write(&rt.followed, offset.to_string()) {
            tracing::warn!(error = %e, file = %rt.followed.display(), "read position not saved");
        }
    }

    async fn send(&self, h: &WorkerHandle, text: &str) -> EngineResult<()> {
        let rt = self.rt(h)?;
        let thread = json!(rt.session_id);
        if text.starts_with("/compact") {
            return self.call(&rt, "thread/compact/start", json!({"threadId": thread})).await;
        }
        if text.trim() == "/quit" {
            return Ok(());
        }
        let turn = lock(&rt.link.turn).clone();
        match turn {
            Some(turn) => self.call(&rt, "turn/steer", json!({"threadId": thread, "expectedTurnId": turn, "input": text_input(text)})).await,
            None => {
                let mut params = json!({"threadId": thread, "input": text_input(text)});
                if !rt.model.is_empty() {
                    params["model"] = json!(rt.model);
                }
                if let Some(effort) = &rt.effort {
                    params["effort"] = json!(effort);
                }
                self.call(&rt, "turn/start", params).await
            }
        }
    }

    async fn events(&self, h: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(h)?.feed.take_events()
    }

    async fn request_handoff(&self, h: &WorkerHandle, path: &Path) -> EngineResult<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Failed(e.to_string()))?;
        }
        self.send(h, &handoff_prompt(path)).await?;
        let started = Instant::now();
        while started.elapsed() < self.cfg.handoff_wait {
            if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        Err(EngineError::HandoffMissing)
    }

    async fn press(&self, h: &WorkerHandle, key: Key) -> EngineResult<()> {
        let rt = self.rt(h)?;
        match key {
            Key::Escape => {
                let turn = lock(&rt.link.turn).clone();
                match turn {
                    Some(turn) => self.call(&rt, "turn/interrupt", json!({"threadId": rt.session_id, "turnId": turn})).await,
                    None => Ok(()),
                }
            }
            Key::CtrlB => Err(EngineError::Failed("codex has no background commands".into())),
            Key::Enter => Err(EngineError::Failed("codex takes no bare Enter".into())),
            Key::PlanChoice(_) => Err(EngineError::Failed("codex has no plan dialog".into())),
            Key::ClearInput(_) => Err(EngineError::Failed("codex input is not cleared by key".into())),
        }
    }

    async fn stop(&self, h: &WorkerHandle) -> EngineResult<()> {
        self.stop_now(&h.name).await
    }

    async fn alive(&self, h: &WorkerHandle) -> bool {
        self.alive_name(&h.name).await
    }

    async fn process(&self, h: &WorkerHandle) -> Option<u32> {
        tmux::pane_pid(self.tmux.as_ref(), &h.name).await
    }

    async fn applied(&self, h: &WorkerHandle) -> Option<Applied> {
        lock(&self.rt(h).ok()?.applied).clone()
    }

    async fn session_id(&self, h: &WorkerHandle) -> Option<String> {
        self.rt(h).ok().map(|r| r.session_id.clone())
    }

    async fn live_names(&self) -> Vec<String> {
        match self.run(tmux::list_sessions()).await {
            Ok(o) if o.success => o.stdout.lines().filter(|l| l.starts_with("nier-")).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        self.run(tmux::kill_session(name)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Access;

    #[test]
    fn what_codex_applied_is_kept_as_it_says_it() {
        let answer = |profile: Value, sandbox: Value| json!({"result": {"activePermissionProfile": profile, "sandbox": sandbox}});
        let writes = |network: bool| json!({"type": "workspaceWrite", "networkAccess": network});
        let cases = [
            (true, answer(json!({"id": "nier_sub"}), writes(false)), None, Some(false)),
            (false, answer(json!({"id": "example-profile"}), writes(true)), Some("example-profile"), Some(true)),
            (false, answer(json!({"id": ":danger-full-access"}), json!({"type": "dangerFullAccess"})), None, None),
            (false, answer(Value::Null, json!({"type": "dangerFullAccess"})), None, None),
            (false, json!({"result": {}}), None, None),
        ];
        for (profiled, response, managed, network) in cases {
            assert_eq!(applied_of(&response, profiled), Applied { managed_profile: managed.map(String::from), network }, "{response}");
        }
    }

    #[test]
    fn a_managed_start_needs_the_profile_of_the_administrator() {
        let answer = |profile: Value| json!({"result": {"activePermissionProfile": profile}});
        let asked = json!({"method": "thread/start"});
        let cases = [
            (answer(json!({"id": "example-profile"})), true),
            (answer(json!({"id": ":danger-full-access"})), false),
            (answer(Value::Null), false),
            (json!({"result": {}}), false),
        ];
        for (response, applied) in cases {
            assert_eq!(refusal(&asked, &response, false, true).is_none(), applied, "{response}");
            assert!(refusal(&asked, &response, false, false).is_none(), "{response}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn script_makes_the_fifo_holds_it_open_keeps_the_pane_tty_open_and_keeps_secrets_out_of_the_command_line() {
        let cfg = CodexConfig::new("/home/user/.local/bin/codex".into(), "/w".into(), "/opt/nier bin/nier".into(), "/sock".into());
        let script = server_script(&cfg, Path::new("/w/7"), None);
        assert_eq!(script, r#"mkfifo /w/7/in && exec 3<>/w/7/in && exec 4>&2 && exec /home/user/.local/bin/codex app-server --listen stdio:// -c 'mcp_servers.nier.command="/opt/nier bin/nier"' -c 'mcp_servers.nier.args=["mcp"]' -c 'mcp_servers.nier.env_vars=["NIER_WORKER_TOKEN","NIER_AGENT_KEY","NIER_SOCKET"]' <&3 >>/w/7/out.jsonl 2>>/w/7/err.log"#);
        assert!(script.starts_with("mkfifo /w/7/in && exec 3<>/w/7/in && exec 4>&2 && exec /home/user/.local/bin/codex app-server --listen stdio:// "), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.command="/opt/nier bin/nier"'"#), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.args=["mcp"]'"#), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.env_vars=["NIER_WORKER_TOKEN","NIER_AGENT_KEY","NIER_SOCKET"]'"#), "{script}");
        assert!(script.ends_with("<&3 >>/w/7/out.jsonl 2>>/w/7/err.log"), "{script}");
        assert!(!script.contains("tok"));
    }

    fn limits(access: Access) -> Limits {
        Limits { access, network: false, writable: vec!["/t/topic".into()], deny_read: vec![], managed: false }
    }

    #[cfg(unix)]
    #[test]
    fn a_sub_agents_server_has_no_nier_tools_and_its_settings_are_quoted() {
        let cfg = CodexConfig::new("codex".into(), "/w".into(), "/opt/nier".into(), "/sock".into());
        let script = server_script(&cfg, Path::new("/w/sub-7"), Some((&limits(Access::Full), Path::new("/t/it's"))));
        assert_eq!(script, r#"mkfifo /w/sub-7/in && exec 3<>/w/sub-7/in && exec 4>&2 && exec codex app-server --listen stdio:// -c agents.enabled=false -c 'web_search="disabled"' -c 'projects={"/t/it'\''s"={trust_level="trusted"}}' <&3 >>/w/sub-7/out.jsonl 2>>/w/sub-7/err.log"#);
    }

    #[test]
    fn a_thread_names_a_sandbox_or_a_profile_and_never_both() {
        let spec = |limits| WorkerSpec { cwd: "/t/topic".into(), limits, ..Default::default() };
        assert_eq!(thread_params(&spec(None), None), json!({"cwd": "/t/topic", "approvalPolicy": "never", "sandbox": "danger-full-access"}));
        assert_eq!(thread_params(&spec(Some(limits(Access::Full))), None), thread_params(&spec(None), None));
        for access in [Access::Read, Access::Work] {
            assert_eq!(thread_params(&spec(Some(limits(access))), None), json!({"cwd": "/t/topic", "approvalPolicy": "never", "permissions": "nier_sub"}));
        }
    }

    #[test]
    fn server_requests_are_answered_with_method_not_found() {
        let e = error_response(&json!("abc"), "item/tool/requestUserInput");
        assert_eq!(e, json!({"id": "abc", "error": {"code": -32601, "message": "Nier runs Codex in Auto and does not answer item/tool/requestUserInput"}}));
    }
}
