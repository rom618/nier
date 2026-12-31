mod follow;

use super::transcript::{Parser, parse_timestamp_ms, project_dir};
use crate::util::text::{clip_chars, first_line};
use crate::engine::{Cut, EngineEventKind, STOP_CUT};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use utoipa::ToSchema;

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq)]
pub struct SubAgentInfo {
    pub agent_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub desc: String,
    pub prompt: String,
    pub model: String,
    pub effort: String,
    pub parent: Option<String>,
    pub depth: i64,
    pub state: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub active_ms: i64,
    pub active_until: Option<i64>,
    pub last_active: i64,
    pub turns: i64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub background: bool,
    pub now: String,
    /// Set when a plug-in's hook wrote an answer: Claude Code did not give it.
    #[serde(skip)]
    pub by_plugin: bool,
    /// Set while the last record of the sub-agent is a cut answer.
    #[serde(skip)]
    pub cut: Option<Cut>,
    /// When it was last given something to do.
    #[serde(skip)]
    asked: i64,
    /// Set while the last record of the sub-agent is an API error.
    #[serde(skip)]
    errored: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq)]
pub struct Step {
    pub m: Option<String>,
    pub tool: Option<String>,
    pub arg: Option<String>,
    pub res: Option<String>,
    pub out: Option<String>,
    pub note: Option<String>,
}

pub fn subagents_dir(projects_dir: &Path, cwd: &Path, session: &str) -> PathBuf {
    project_dir(projects_dir, cwd).join(session).join("subagents")
}

fn agent_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.strip_prefix("agent-")?.to_string();
            Some((stem, p))
        })
        .collect();
    out.sort();
    out
}

fn tool_arg(input: &Value) -> String {
    for key in ["command", "file_path", "pattern", "description", "prompt", "url", "path"] {
        if let Some(s) = input.get(key).and_then(Value::as_str) {
            return clip_chars(s, 200);
        }
    }
    clip_chars(&input.to_string(), 200)
}

fn summary_of(content: &str) -> String {
    let lines = content.lines().filter(|l| !l.is_empty()).count();
    match lines {
        0 => "no output".into(),
        1 => clip_chars(content.trim(), 40),
        n => format!("{n} lines"),
    }
}

#[derive(Default)]
struct TurnClock {
    pending: std::collections::HashSet<String>,
    closed: bool,
    asked: i64,
    last: Option<i64>,
    active_ms: i64,
    turns: i64,
}

impl TurnClock {
    fn read(&mut self, line: &Value) {
        let role = line["type"].as_str().unwrap_or("");
        let Some(ts) = line["timestamp"].as_str().and_then(parse_timestamp_ms) else { return };
        if role != "user" && role != "assistant" {
            return;
        }
        let content = &line["message"]["content"];
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        let injected = line["isMeta"] == true && line["origin"].is_null();
        let prompt = role == "user" && !injected && !parts.iter().any(|p| p["type"] == "tool_result");
        match self.last {
            None => self.turns = 1,
            Some(_) if self.closed && prompt => self.turns += 1,
            Some(last) => self.active_ms += ts - last,
        }
        self.last = Some(ts);
        if prompt {
            self.asked = ts;
        }
        for p in parts {
            match p["type"].as_str() {
                Some("tool_use") => {
                    self.pending.extend(p["id"].as_str().map(str::to_string));
                    self.closed = false;
                }
                Some("tool_result") => {
                    p["tool_use_id"].as_str().map(|id| self.pending.remove(id));
                    self.closed = false;
                }
                Some("text") if role == "assistant" => self.closed = self.pending.is_empty(),
                _ => {}
            }
        }
        let said = content.as_str().or_else(|| parts.iter().find_map(|p| p["text"].as_str())).unwrap_or("");
        if role == "user" && said.starts_with("[Request interrupted by user") {
            self.pending.clear();
            self.closed = true;
        } else if prompt {
            self.closed = false;
        }
    }
}

pub fn describe(agent_id: &str, jsonl: &Path) -> Option<SubAgentInfo> {
    read_agent(agent_id, jsonl).map(|(info, _)| info)
}

/// When Claude Code last reported each agent over, and how.
type Ended = std::collections::HashMap<String, (i64, End)>;

/// How Claude Code says a task ended; of two ends told at the same time the later variant wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum End {
    Done,
    Stopped,
    Failed,
}

impl End {
    pub fn of(status: &str) -> Self {
        match status {
            "failed" => Self::Failed,
            "killed" | "stopped" => Self::Stopped,
            _ => Self::Done,
        }
    }

    pub fn state(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }
}

/// Claude Code sends status completed for an agent that stopped to wait for a command it left in the background; it goes on by itself later.
const WAITING_MARK: &str = "is waiting on its own background work</summary>";

#[derive(Default)]
struct Transcript {
    parser: Parser,
    clock: TurnClock,
    told: Notices,
    info: SubAgentInfo,
    last_ts: i64,
    by_plugin: bool,
}

/// Claude Code gives this id to a message a plugin's hook wrote: the declared model did not run.
pub(crate) const PLUGIN_MESSAGE_ID: &str = "msg_hook_";

impl follow::Feed for Transcript {
    fn feed(&mut self, line: &str) {
        self.told.feed(line);
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            if v["type"] == "attachment" {
                return;
            }
            self.clock.read(&v);
            if v["type"] == "user" {
                self.info.cut = None;
                self.info.errored = None;
            } else if v["type"] == "assistant" {
                self.info.errored = (v["isApiErrorMessage"] == true).then(|| v["timestamp"].as_str().and_then(parse_timestamp_ms)).flatten();
            }
            self.by_plugin |= v["message"]["id"].as_str().is_some_and(|id| id.starts_with(PLUGIN_MESSAGE_ID));
        }
        for e in self.parser.parse_line(line) {
            if let Some(ts) = e.ts {
                if self.info.started == 0 {
                    self.info.started = ts;
                }
                self.last_ts = ts;
            }
            self.take(e.kind);
        }
    }
}

impl Transcript {
    fn take(&mut self, event: EngineEventKind) {
        let info = &mut self.info;
        match event {
            EngineEventKind::UserText { text } if info.prompt.is_empty() => info.prompt = clip_chars(&text, 2000),
            EngineEventKind::AssistantText { text, stop_reason, .. } => {
                info.cut = (stop_reason.as_deref() == Some(STOP_CUT)).then(|| Cut { at: self.last_ts, error: text.clone() });
                info.now = clip_chars(first_line(&text), 120);
                info.last_active = self.last_ts;
            }
            EngineEventKind::ToolCall { name, input, .. } => {
                info.cut = None;
                info.now = format!("{name} {}", clip_chars(&tool_arg(&input), 80));
                info.last_active = self.last_ts;
            }
            EngineEventKind::Usage { model, input, cache_write, cache_read, output, .. } => {
                info.tokens = input + cache_write + cache_read;
                info.input_tokens += input;
                info.output_tokens += output;
                info.cache_read_tokens += cache_read;
                info.cache_write_tokens += cache_write;
                if info.model.is_empty() {
                    info.model = model;
                }
            }
            _ => {}
        }
    }

    fn so_far(&self) -> SubAgentInfo {
        let active_until = self.clock.last.filter(|_| !self.clock.closed);
        SubAgentInfo { active_ms: self.clock.active_ms, active_until, turns: self.clock.turns, asked: self.clock.asked, ..self.info.clone() }
    }
}

static AGENTS: follow::Cache<Transcript> = LazyLock::new(Default::default);
static SESSIONS: follow::Cache<Notices> = LazyLock::new(Default::default);

fn meta_of(jsonl: &Path) -> Value {
    std::fs::read_to_string(jsonl.with_extension("meta.json")).ok().and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null)
}

fn without_prefix(kind: &str) -> &str {
    kind.rsplit(':').next().unwrap_or(kind)
}

fn type_in(meta: &Value) -> &str {
    meta.get("agentType").and_then(Value::as_str).unwrap_or("agent")
}

/// The agent type declared beside a sub-agent's file, without its plug-in prefix.
pub(crate) fn short_type_of(jsonl: &Path) -> String {
    without_prefix(type_in(&meta_of(jsonl))).to_string()
}

fn read_agent(agent_id: &str, jsonl: &Path) -> Option<(SubAgentInfo, Ended)> {
    let (read, last_ts, told, by_plugin) = follow::read(&AGENTS, jsonl, |t| (t.so_far(), t.last_ts, t.told.ended.clone(), t.by_plugin))?;
    let meta = meta_of(jsonl);
    let text = |key: &str| meta.get(key).and_then(Value::as_str);
    let finished = meta.get("finished").and_then(Value::as_bool).unwrap_or(false);
    let kind = type_in(&meta);
    let declared = || text("model").filter(|m| !m.is_empty()).map(str::to_string).unwrap_or_else(|| read.model.clone());
    let info = SubAgentInfo {
        agent_id: agent_id.to_string(),
        kind: kind.to_string(),
        desc: text("description").unwrap_or("").to_string(),
        model: if by_plugin { without_prefix(kind).to_string() } else { declared() },
        by_plugin,
        effort: text("effort").unwrap_or("").to_string(),
        parent: text("parentAgentId").map(str::to_string),
        depth: meta.get("spawnDepth").and_then(Value::as_i64).unwrap_or(0),
        state: if finished { "done" } else { "running" }.into(),
        ended: finished.then_some(last_ts),
        background: meta.get("requestNonInteractive").and_then(Value::as_bool).unwrap_or(false),
        ..read
    };
    Some((info, told))
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{name}>"))? + start;
    Some(text[start..end].trim())
}

#[derive(Default)]
struct Notices {
    ended: Ended,
    seen: std::collections::HashSet<String>,
    held: Vec<String>,
}

impl Notices {
    fn record(&mut self, line: &str, ts: i64) {
        if let (Some(id), Some(status)) = (tag(line, "task-id"), tag(line, "status"))
            && status != "running"
            && !line.contains(WAITING_MARK)
        {
            let told = (ts, End::of(status));
            let kept = self.ended.entry(id.to_string()).or_insert(told);
            if ts >= kept.0 {
                *kept = told;
            }
        }
    }
}

impl follow::Feed for Notices {
    fn feed(&mut self, line: &str) {
        let notification = line.contains("<task-notification>");
        if !notification && self.held.is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        if let Some(ts) = ts {
            for held in std::mem::take(&mut self.held) {
                self.record(&held, ts);
            }
        }
        if !notification {
            return;
        }
        match ts {
            Some(ts) => self.record(line, ts),
            None if v.get("type").and_then(Value::as_str) == Some("api-request-blob") => {
                if v.get("hash").and_then(Value::as_str).is_some_and(|h| self.seen.insert(h.to_string())) {
                    self.held.push(line.to_string());
                }
            }
            None => {}
        }
    }
}

pub fn list(projects_dir: &Path, cwd: &Path, session: &str) -> Vec<SubAgentInfo> {
    list_in(&subagents_dir(projects_dir, cwd, session))
}

pub fn list_in(dir: &Path) -> Vec<SubAgentInfo> {
    let (mut found, told): (Vec<SubAgentInfo>, Vec<Ended>) = agent_files(dir).into_iter().filter_map(|(id, p)| read_agent(&id, &p)).unzip();
    let told: std::collections::HashMap<String, Ended> = found.iter().map(|i| i.agent_id.clone()).zip(told).collect();
    let main = if found.is_empty() {
        Ended::new()
    } else {
        dir.parent().and_then(|s| follow::read(&SESSIONS, &s.with_extension("jsonl"), |n| n.ended.clone())).unwrap_or_default()
    };
    for info in &mut found {
        let by_parent = info.parent.as_ref().and_then(|p| told.get(p)).and_then(|t| t.get(&info.agent_id));
        let since = info.last_active.max(info.asked);
        match main.get(&info.agent_id).into_iter().chain(by_parent).max().filter(|t| t.0 >= since) {
            Some(&(at, end)) if end != End::Done || info.state == "running" => {
                info.state = end.state().into();
                info.ended = Some(at);
            }
            None if info.errored.is_some() => {
                info.state = "failed".into();
                info.ended = info.errored;
            }
            _ => {}
        }
    }
    found
}

pub fn dir_of_transcript(transcript_path: &Path) -> PathBuf {
    transcript_path.with_extension("").join("subagents")
}

pub fn transcript(projects_dir: &Path, cwd: &Path, session: &str, agent_id: &str) -> Option<Vec<Step>> {
    transcript_in(&subagents_dir(projects_dir, cwd, session), agent_id)
}

/// What an agent said and the tools it ran, each with what the tool answered.
pub fn steps_of(events: impl IntoIterator<Item = EngineEventKind>) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    let mut by_tool: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for kind in events {
        match kind {
            EngineEventKind::AssistantText { text, .. } => steps.push(Step { m: Some(text), ..Default::default() }),
            EngineEventKind::ToolCall { id, name, input } => {
                by_tool.insert(id, steps.len());
                steps.push(Step { tool: Some(name), arg: Some(tool_arg(&input)), ..Default::default() });
            }
            EngineEventKind::ToolResult { tool_use_id, content, .. } => {
                if let Some(i) = by_tool.get(&tool_use_id) {
                    steps[*i].res = Some(summary_of(&content));
                    steps[*i].out = Some(clip_chars(&content, 20_000));
                }
            }
            _ => {}
        }
    }
    steps
}

pub fn transcript_in(dir: &Path, agent_id: &str) -> Option<Vec<Step>> {
    if !agent_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let path = dir.join(format!("agent-{agent_id}.jsonl"));
    let text = std::fs::read_to_string(path).ok()?;
    let mut parser = Parser::new();
    Some(steps_of(text.lines().flat_map(|line| parser.parse_line(line)).map(|e| e.kind)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(dir: &Path) -> PathBuf {
        let sub = dir.join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let lines = [
            json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "find the bug"}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-30T10:00:05.000Z", "message": {"id": "m1", "model": "haiku", "content": [{"type": "text", "text": "looking"}, {"type": "tool_use", "id": "t1", "name": "Grep", "input": {"pattern": "bug"}}], "usage": {"input_tokens": 10, "cache_read_input_tokens": 100, "output_tokens": 5}}}),
            json!({"type": "user", "uuid": "u2", "timestamp": "2026-11-30T10:00:08.000Z", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a.rs:1\nb.rs:2"}]}}),
            json!({"type": "assistant", "uuid": "a2", "timestamp": "2026-11-30T10:00:08.000Z", "message": {"id": "m2", "model": "haiku", "content": [], "usage": {"input_tokens": 2, "cache_creation_input_tokens": 30, "cache_read_input_tokens": 120, "output_tokens": 7}}}),
        ];
        std::fs::write(sub.join("agent-abc123.jsonl"), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        std::fs::write(sub.join("agent-abc123.meta.json"), json!({"agentType": "Explore", "description": "Find the bug", "model": "haiku", "finished": false}).to_string()).unwrap();
        sub
    }

    #[test]
    fn the_steps_of_a_runs_events_are_those_of_its_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let text = std::fs::read_to_string(sub.join("agent-abc123.jsonl")).unwrap();
        let mut parser = Parser::new();
        let steps = steps_of(text.lines().flat_map(|line| parser.parse_line(line)).map(|e| e.kind).collect::<Vec<_>>());
        assert_eq!(Some(&steps), transcript_in(&sub, "abc123").as_ref());
        let told: Vec<_> = steps.iter().map(|s| (s.m.as_deref(), s.tool.as_deref(), s.arg.as_deref(), s.res.as_deref())).collect();
        assert_eq!(told, [(Some("looking"), None, None, None), (None, Some("Grep"), Some("bug"), Some("2 lines"))]);
    }

    #[test]
    fn an_agent_answered_by_a_plugin_shows_its_type_not_the_declared_model() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        std::fs::write(sub.join("agent-abc123.meta.json"), json!({"agentType": "other-engines:large", "model": "claude-haiku-5-5"}).to_string()).unwrap();
        let path = sub.join("agent-abc123.jsonl");
        assert_eq!(describe("abc123", &path).unwrap().model, "claude-haiku-5-5", "a plugin's agent type that really runs on the declared model");
        let hooked = std::fs::read_to_string(&path).unwrap().replace("\"m1\"", "\"msg_hook_1\"");
        let path = sub.join("agent-def456.jsonl");
        std::fs::write(&path, hooked).unwrap();
        std::fs::copy(sub.join("agent-abc123.meta.json"), sub.join("agent-def456.meta.json")).unwrap();
        assert_eq!(describe("def456", &path).unwrap().model, "large");
    }

    #[test]
    fn a_sub_agent_is_cut_until_somebody_writes_to_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path()).join("agent-abc123.jsonl");
        let more = |line: Value| {
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, format!("{text}{line}\n")).unwrap();
            describe("abc123", &path).unwrap().cut
        };
        let error = "API Error: Can't reach the API server (EAI_AGAIN)";
        let cut = more(json!({"type": "assistant", "uuid": "a3", "timestamp": "2026-11-30T10:00:09.000Z", "isApiErrorMessage": true, "error": "server_error", "apiError": "connection_failed", "message": {"id": "m3", "model": "<synthetic>", "content": [{"type": "text", "text": error}], "usage": {"input_tokens": 0, "output_tokens": 0}}}));
        assert_eq!(cut.map(|c| (c.error, c.at % 60_000)), Some((error.to_string(), 9000)));
        let woken = more(json!({"type": "user", "uuid": "u3", "isMeta": true, "origin": {"kind": "coordinator"}, "timestamp": "2026-11-30T10:05:00.000Z", "message": {"content": "carry on"}}));
        assert_eq!(woken, None);
    }

    #[test]
    fn what_an_agent_is_doing_is_its_first_line_that_is_not_blank() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path()).join("agent-abc123.jsonl");
        let said = json!({"type": "assistant", "uuid": "a3", "timestamp": "2026-11-30T10:00:09.000Z", "message": {"id": "m3", "model": "haiku", "content": [{"type": "text", "text": "\n  \nfound it\nand more"}]}});
        std::fs::write(&path, format!("{}{said}\n", std::fs::read_to_string(&path).unwrap())).unwrap();
        assert_eq!(describe("abc123", &path).unwrap().now, "found it");
    }

    #[test]
    fn describe_reads_meta_and_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let info = describe("abc123", &sub.join("agent-abc123.jsonl")).unwrap();
        assert_eq!((info.kind.as_str(), info.desc.as_str(), info.model.as_str(), info.state.as_str()), ("Explore", "Find the bug", "haiku", "running"));
        assert_eq!(info.prompt, "find the bug");
        assert_eq!((info.tokens, info.input_tokens, info.output_tokens, info.cache_read_tokens, info.cache_write_tokens), (152, 12, 12, 220, 30));
        assert_eq!(info.now, "Grep bug");
        assert!(info.started > 0 && info.ended.is_none());
        std::fs::write(sub.join("agent-abc123.meta.json"), json!({"agentType": "Explore", "finished": true}).to_string()).unwrap();
        let done = describe("abc123", &sub.join("agent-abc123.jsonl")).unwrap();
        assert_eq!(done.state, "done");
        assert_eq!(done.ended, Some(done.started + 8000));
    }

    #[test]
    fn start_is_the_task_not_the_parent_lines_copied_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let path = sub.join("agent-abc123.jsonl");
        let plain = describe("abc123", &path).unwrap().started;
        let copied = json!({"type": "attachment", "uuid": "x0", "timestamp": "2026-11-30T09:30:00.000Z", "attachment": {"type": "queued_command", "prompt": "an older turn of the parent", "origin": {"kind": "unclassified"}}}).to_string();
        let body = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{copied}\n{body}")).unwrap();
        let info = describe("abc123", &path).unwrap();
        assert!(plain > 0);
        assert_eq!(info.started, plain);
        assert_eq!(info.prompt, "find the bug");
    }

    fn at(role: &str, ts: &str, content: serde_json::Value) -> serde_json::Value {
        json!({"type": role, "timestamp": format!("2026-11-{ts}.000Z"), "message": {"content": content}})
    }

    fn write_lines(path: &Path, lines: &[serde_json::Value]) {
        std::fs::write(path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    }

    #[test]
    fn an_agent_that_waits_for_its_own_background_command_is_still_running() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let main = dir.path().join("sess.jsonl");
        let notice = |ts: &str, summary: &str| at("user", ts, json!(format!("<task-notification>\n<task-id>abc123</task-id>\n<status>completed</status>\n<summary>Agent \"Find the bug\" {summary}</summary>\n</task-notification>")));
        let waiting = notice("30T10:01:00", "is waiting on its own background work");
        write_lines(&main, std::slice::from_ref(&waiting));
        let info = list_in(&sub).remove(0);
        assert_eq!((info.state.as_str(), info.ended), ("running", None));
        write_lines(&main, &[waiting, notice("30T10:05:00", "finished")]);
        let info = list_in(&sub).remove(0);
        assert_eq!(info.state, "done");
        assert_eq!(info.ended, Some(info.started + 300_000));
    }

    #[test]
    fn a_sub_agent_claude_code_reports_failed_is_failed_until_it_is_resumed() {
        // Recorded from Claude Code 2.1.358: the network cut during the reply, then SendMessage once it was back.
        let agent = include_str!("../../../tests/fixtures/subagent-resumed/agent.jsonl");
        let session = include_str!("../../../tests/fixtures/subagent-resumed/session.jsonl");
        let meta: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/subagent-resumed/agent.meta.json")).unwrap();
        let stage = |until: &str, finished: bool, told: bool| {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sess").join("subagents");
            std::fs::create_dir_all(&sub).unwrap();
            let before = |text: &str| text.lines().filter(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["timestamp"].as_str().unwrap() < until).map(|l| format!("{l}\n")).collect::<String>();
            std::fs::write(sub.join("agent-ab2617f8d170796d9.jsonl"), before(agent)).unwrap();
            let mut meta = meta.clone();
            meta["finished"] = finished.into();
            std::fs::write(sub.join("agent-ab2617f8d170796d9.meta.json"), meta.to_string()).unwrap();
            std::fs::write(dir.path().join("sess.jsonl"), if told { before(session) } else { String::new() }).unwrap();
            list_in(&sub).remove(0)
        };
        for finished in [false, true] {
            assert_eq!(stage("2026-12-28T20:30", finished, true).state, "failed", "told it failed, finished {finished}");
        }
        assert_eq!(stage("2026-12-28T20:30", true, false).state, "failed", "no notification: its last record is the API error");
        assert_eq!(stage("2026-12-28T20:30:29", false, true).state, "running", "resumed");
        let done = stage("2026-12-28T21", true, true);
        assert_eq!(done.state, "done");
    }

    #[test]
    fn a_sub_agent_claude_code_reports_killed_is_stopped() {
        // Recorded from Claude Code 2.1.358: a background agent stopped with TaskStop.
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("agent-a56f050ee90df74dc.jsonl"), include_str!("../../../tests/fixtures/background-ends/agent.jsonl")).unwrap();
        std::fs::write(sub.join("agent-a56f050ee90df74dc.meta.json"), include_str!("../../../tests/fixtures/background-ends/agent.meta.json")).unwrap();
        std::fs::write(dir.path().join("sess.jsonl"), include_str!("../../../tests/fixtures/background-ends/session.jsonl")).unwrap();
        assert_eq!(list_in(&sub)[0].state, "stopped");
    }

    #[test]
    fn active_time_skips_the_pause_between_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-t.jsonl");
        let call = json!([{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "sleep 540"}}]);
        let result = json!([{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]);
        let text = |t: &str| json!([{"type": "text", "text": t}]);
        let mut resume = at("user", "30T20:10:00", json!("The coordinator sent a message while you were working:\nresume"));
        resume["isMeta"] = json!(true);
        resume["origin"] = json!({"kind": "coordinator"});
        let mut hook = at("user", "30T20:11:00", json!("Stop hook feedback: clean up"));
        hook["isMeta"] = json!(true);
        let mut lines = vec![
            at("user", "30T10:00:00", json!("go")),
            at("assistant", "30T10:00:30", call.clone()),
            at("user", "30T10:09:30", result),
            at("assistant", "30T10:10:00", text("done")),
            resume,
            at("assistant", "30T20:11:00", text("done again")),
            hook,
            at("assistant", "30T20:11:30", call),
        ];
        write_lines(&path, &lines);
        let info = describe("t", &path).unwrap();
        assert_eq!((info.active_ms, info.turns), (690_000, 2));
        assert_eq!(info.active_until, Some(info.started + 36_690_000));
        lines.push(at("user", "30T20:12:00", json!([{"type": "text", "text": "[Request interrupted by user]"}])));
        lines.push(at("user", "30T23:12:00", json!("carry on")));
        lines.push(at("assistant", "30T23:12:10", text("over")));
        write_lines(&path, &lines);
        let after = describe("t", &path).unwrap();
        assert_eq!((after.active_ms, after.turns, after.active_until), (730_000, 3, None));
    }

    fn nested(dir: &Path, id: &str, meta: serde_json::Value, lines: &[serde_json::Value]) {
        write_lines(&dir.join(format!("agent-{id}.jsonl")), lines);
        std::fs::write(dir.join(format!("agent-{id}.meta.json")), meta.to_string()).unwrap();
    }

    fn told(ts: &str, id: &str) -> serde_json::Value {
        let prompt = format!("<task-notification>\n<task-id>{id}</task-id>\n<status>killed</status>\n</task-notification>");
        json!({"type": "attachment", "timestamp": format!("2026-11-{ts}.000Z"), "attachment": {"type": "queued_command", "prompt": prompt}})
    }

    #[test]
    fn nested_agent_has_its_parent_and_depth() {
        let dir = tempfile::tempdir().unwrap();
        let go = [at("user", "30T10:00:00", json!("go"))];
        nested(dir.path(), "p", json!({"spawnDepth": 1, "effort": "high"}), &go);
        nested(dir.path(), "c", json!({"parentAgentId": "p", "spawnDepth": 2}), &go);
        let got: Vec<_> = list_in(dir.path()).into_iter().map(|i| (i.agent_id, i.parent, i.depth, i.effort)).collect();
        assert_eq!(got, [("c".into(), Some("p".into()), 2, String::new()), ("p".into(), None, 1, "high".into())]);
    }

    #[test]
    fn nested_agent_ends_by_notification_in_its_parents_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let go = at("user", "30T10:00:00", json!("go"));
        nested(&sub, "p", json!({}), &[go.clone()]);
        nested(&sub, "c", json!({"parentAgentId": "p"}), std::slice::from_ref(&go));
        nested(&sub, "other", json!({}), &[go.clone(), told("30T10:00:09", "c")]);
        assert_eq!(list_in(&sub)[0].state, "running");
        nested(&sub, "p", json!({}), &[go, told("30T10:00:07", "c")]);
        let child = &list_in(&sub)[0];
        assert_eq!((child.state.as_str(), child.ended), ("stopped", Some(child.started + 7000)));
    }

    #[test]
    fn forked_skill_without_tool_use_id_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        nested(&sub, "p", json!({"agentType": "team:helper", "finished": true}), &[told("30T10:00:02", "f")]);
        let lines = [at("user", "30T10:00:00", json!("Review target")), at("user", "30T10:00:02", json!([{"type": "text", "text": "[Request interrupted by user]"}]))];
        nested(&sub, "f", json!({"name": "code-review", "description": "/code-review", "parentAgentId": "p", "spawnDepth": 2, "model": "sol"}), &lines);
        let fork = &list_in(&sub)[0];
        assert_eq!((fork.agent_id.as_str(), fork.state.as_str(), fork.active_ms, fork.last_active), ("f", "stopped", 2000, 0));
    }

    #[test]
    fn notification_ends_agent_whose_meta_lost_finished() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let note = |ts: &str, id: &str, status: &str| json!({"type": "queue-operation", "timestamp": ts, "content": format!("<task-notification>\n<task-id>{id}</task-id>\n<status>{status}</status>\n</task-notification>")}).to_string();
        let parent = dir.path().join("sess.jsonl");
        std::fs::write(&parent, note("2026-11-30T10:00:03.000Z", "abc123", "completed") + "\n").unwrap();
        assert_eq!(list_in(&sub)[0].state, "running");
        std::fs::write(&parent, [note("2026-11-30T10:00:03.000Z", "abc123", "completed"), note("2026-11-30T10:00:09.000Z", "other", "killed"), note("2026-11-30T10:00:10.000Z", "abc123", "completed")].join("\n")).unwrap();
        let info = &list_in(&sub)[0];
        assert_eq!(info.state, "done");
        assert_eq!(info.ended, Some(info.started + 10_000));
    }

    fn blob_line() -> String {
        let content = "<task-notification>\n<task-id>abc123</task-id>\n<status>killed</status>\n</task-notification>";
        json!({"type": "api-request-blob", "hash": "h1", "message": {"role": "system", "content": content}}).to_string()
    }

    fn request_line(ts: &str) -> String {
        json!({"type": "api-request", "timestamp": ts}).to_string()
    }

    #[test]
    fn blob_notification_is_dated_by_next_timestamped_line() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let parent = dir.path().join("sess.jsonl");
        std::fs::write(&parent, [blob_line(), request_line("2026-11-30T10:00:20.000Z")].join("\n")).unwrap();
        let info = &list_in(&sub)[0];
        assert_eq!(info.state, "stopped");
        assert_eq!(info.ended, Some(info.started + 20_000));
    }

    #[test]
    fn rewritten_blob_does_not_end_resumed_agent() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let message = json!({"id": "m3", "model": "haiku", "content": [{"type": "text", "text": "resumed"}]});
        let late = json!({"type": "assistant", "uuid": "a3", "timestamp": "2026-11-30T10:00:30.000Z", "message": message});
        let path = sub.join("agent-abc123.jsonl");
        let mut body = std::fs::read_to_string(&path).unwrap();
        body.push_str(&(late.to_string() + "\n"));
        std::fs::write(&path, body).unwrap();
        let parent = dir.path().join("sess.jsonl");
        let lines = [blob_line(), request_line("2026-11-30T10:00:20.000Z"), blob_line(), request_line("2026-11-30T10:00:40.000Z")];
        std::fs::write(&parent, lines.join("\n")).unwrap();
        assert_eq!(list_in(&sub)[0].state, "running");
    }

    #[test]
    fn transcript_merges_results_into_tool_steps() {
        let dir = tempfile::tempdir().unwrap();
        fixture(dir.path());
        let cwd = Path::new("/w/x");
        let proj = project_dir(dir.path(), cwd);
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::rename(dir.path().join("sess"), {
            std::fs::create_dir_all(&proj).unwrap();
            proj.join("sess")
        })
        .unwrap();
        let steps = transcript(dir.path(), cwd, "sess", "abc123").unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].m.as_deref(), Some("looking"));
        assert_eq!((steps[1].tool.as_deref(), steps[1].arg.as_deref(), steps[1].res.as_deref()), (Some("Grep"), Some("bug"), Some("2 lines")));
        assert!(transcript(dir.path(), cwd, "sess", "../x").is_none());
        assert!(transcript(dir.path(), cwd, "sess", "nope").is_none());
        let by_file = dir_of_transcript(&proj.join("sess.jsonl"));
        assert_eq!(by_file, proj.join("sess").join("subagents"));
        assert_eq!(list_in(&by_file).len(), 1);
        assert_eq!(transcript_in(&by_file, "abc123").unwrap().len(), 2);
    }
}
