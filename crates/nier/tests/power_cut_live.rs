#![cfg(target_os = "linux")]
mod common;
use nier::services::cut_answer::CUT_PREFIX;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Claude Code as far as Nier's terminal sees it: an input box and a transcript. It answers every message except `slow`, whose reply never ends.
const AGENT: &str = r#"#!/usr/bin/env python3
import datetime, json, os, re, sys, tty, uuid
args = sys.argv[1:]
session = next((args[i + 1] for i, a in enumerate(args) if a in ("--session-id", "--resume")), None)
if session is None:
    sys.exit(0)
folder = os.path.join(os.environ["HOME"], ".claude/projects", re.sub(r"[^A-Za-z0-9-]", "-", os.getcwd()))
os.makedirs(folder, exist_ok=True)

def record(kind, **fields):
    line = {"type": kind, "uuid": str(uuid.uuid4()), "timestamp": datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z"), **fields}
    with open(os.path.join(folder, session + ".jsonl"), "a") as f:
        f.write(json.dumps(line) + "\n")

def read(text):
    record("user", message={"role": "user", "content": text})
    if not text.startswith("slow"):
        usage = {"input_tokens": 100, "output_tokens": 1, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 10}
        record("assistant", message={"id": str(uuid.uuid4()), "role": "assistant", "model": "claude-opus-4-1", "stop_reason": "end_turn", "content": [{"type": "text", "text": "ok"}], "usage": usage})
        record("system", subtype="turn_duration", durationMs=1)

def draw(box):
    rule = "─" * 80
    sys.stdout.write("\x1b[2J\x1b[H" + rule + "\r\n❯ " + box.replace("\n", "\r\n  ") + "\r\n" + rule + "\r\n")
    sys.stdout.flush()

tty.setraw(0)
sys.stdout.write("\x1b[?2004h")
box, data, pasting = "", "", False
draw(box)
while True:
    got = os.read(0, 65536)
    if not got:
        break
    data += got.decode("utf-8", "replace")
    while data:
        mark = "\x1b[201~" if pasting else "\x1b[200~"
        if data.startswith(mark):
            pasting, data = not pasting, data[len(mark):]
            continue
        if data[0] == "\x1b" and len(data) < len(mark):
            break
        key, data = data[0], data[1:]
        if key == "\r" and not pasting:
            if box.strip():
                read(box.strip())
            box = ""
        elif key in "\r\n":
            box += "\n"
        elif key == "\x15":
            box = ""
        elif key >= " ":
            box += key
    draw(box)
"#;

struct Computer {
    home: tempfile::TempDir,
    server: Option<Child>,
    port: u16,
}

impl Computer {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        for dir in ["tmux", "run"] {
            std::fs::create_dir(home.path().join(dir)).unwrap();
        }
        common::fake_program(home.path(), "claude", "");
        std::fs::write(home.path().join("claude"), AGENT).unwrap();
        std::fs::write(home.path().join(".claude.json"), json!({"projects": {home.path().to_str().unwrap(): {"hasTrustDialogAccepted": true}}}).to_string()).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        Self { home, server: None, port }
    }

    fn path(&self, rest: &str) -> PathBuf {
        self.home.path().join(rest)
    }

    /// Nothing of the caller's environment reaches this Nier: another one may be running on this computer.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.env_clear().env("PATH", "/usr/bin:/bin").env("LANG", "C.UTF-8").env("HOME", self.home.path()).env("TMUX_TMPDIR", self.path("tmux")).env("XDG_RUNTIME_DIR", self.path("run"));
        command
    }

    fn start_server(&mut self) {
        let log = std::fs::File::options().create(true).append(true).open(self.path("server.log")).unwrap();
        let child = self.command(env!("CARGO_BIN_EXE_nier")).arg("serve").env("NIER_HTTP", format!("127.0.0.1:{}", self.port)).env("NIER_CLAUDE_BIN", self.path("claude")).env("NIER_UPDATE_URL", "http://127.0.0.1:9").stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap();
        self.server = Some(child);
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = self.command("tmux").args(["-L", "nier"]).args(args).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    /// The server, the terminal and the agent die in the same instant, with no chance to write anything.
    fn cut_power(&mut self) {
        let mut pids = self.tmux(&["display-message", "-p", "#{pid}"]);
        pids.push_str(&self.tmux(&["list-panes", "-a", "-F", "#{pane_pid}"]));
        let pids: Vec<&str> = pids.split_whitespace().collect();
        assert_eq!(pids.len(), 2, "one terminal and one agent");
        let server = self.server.as_mut().unwrap();
        assert!(Command::new("kill").arg("-9").arg(server.id().to_string()).args(&pids).status().unwrap().success());
        server.wait().unwrap();
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let token = std::fs::read_to_string(self.path(".local/state/nier/client-token")).unwrap_or_default();
        let request = reqwest::Client::new().request(method, format!("http://127.0.0.1:{}{path}", self.port)).header("x-nier-client", token.trim());
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        match request.send().await {
            Ok(answer) => answer.json().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        }
    }

    async fn events(&self, thread: i64) -> Vec<Value> {
        self.call(reqwest::Method::GET, &format!("/api/threads/{thread}/events?limit=200"), None).await.as_array().cloned().unwrap_or_default()
    }

    fn sessions(&self) -> Vec<String> {
        let folders = std::fs::read_dir(self.path(".claude/projects")).into_iter().flatten().flatten();
        folders.flat_map(|f| std::fs::read_dir(f.path()).unwrap().flatten()).map(|f| std::fs::read_to_string(f.path()).unwrap()).collect()
    }

    fn transcripts(&self) -> String {
        self.sessions().concat()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.path("server.log")).unwrap_or_default()
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Some(server) = self.server.as_mut() {
            let _ = server.kill();
            let _ = server.wait();
        }
        let _ = self.command("tmux").args(["-L", "nier", "kill-server"]).output();
    }
}

fn texts<'a>(events: &'a [Value], kind: &'a str) -> impl Iterator<Item = &'a str> {
    events.iter().filter(move |e| e["kind"] == kind).filter_map(|e| e["body"]["text"].as_str())
}

async fn until(computer: &Computer, what: &str, done: impl AsyncFn() -> bool) {
    for _ in 0..600 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let panes: String = computer.tmux(&["list-sessions", "-F", "#{session_name}"]).lines().map(|name| format!("--- {name}\n{}", computer.tmux(&["capture-pane", "-p", "-t", name]))).collect();
    panic!("never {what}\ntranscripts: {}\n{panes}\n{}", computer.transcripts(), computer.log());
}

#[tokio::test]
#[ignore = "needs tmux and python3; starts a real server, terminal and agent in a private HOME"]
async fn a_reply_lost_with_server_terminal_and_agent_is_said_and_taken_again() {
    rustls::crypto::ring::default_provider().install_default().unwrap();
    let mut computer = Computer::new();
    computer.start_server();
    until(&computer, "ready", async || computer.call(reqwest::Method::GET, "/api/topics", None).await.is_array()).await;
    let topic = computer.call(reqwest::Method::POST, "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = topic["threads"][0]["id"].as_i64().unwrap_or_else(|| panic!("{topic}\n{}", computer.log()));
    computer.call(reqwest::Method::POST, &format!("/api/threads/{thread}/messages"), Some(json!({"text": "slow: 120"}))).await;
    until(&computer, "read by the agent", async || computer.transcripts().contains("slow: 120")).await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    computer.cut_power();
    computer.start_server();

    until(&computer, "said to be lost", async || texts(&computer.events(thread).await, "notice").any(|t| t == CUT_PREFIX)).await;
    until(&computer, "taken again", async || computer.transcripts().contains(CUT_PREFIX)).await;
    let events = computer.events(thread).await;
    assert_eq!(texts(&events, "notice").filter(|t| *t == CUT_PREFIX).count(), 1);
    assert_eq!(texts(&events, "user_text").filter(|t| t.starts_with(CUT_PREFIX)).count(), 1);
    assert_eq!(texts(&events, "user_text").filter(|t| *t == "slow: 120").count(), 1);
    assert_eq!(computer.transcripts().matches("\"content\": \"slow: 120\"").count(), 1, "the message is not sent again");
    assert!(computer.sessions().iter().any(|s| s.contains("slow: 120") && s.contains(CUT_PREFIX)), "the same session carries on");
}
