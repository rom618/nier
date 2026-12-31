pub mod agy;
pub mod claude_code;
pub mod codex;
pub mod common;
pub mod fake;
pub mod kind;
pub mod limits;
pub mod list_prices;
pub mod multi;
pub mod parse;
pub mod pi;
pub mod profile;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;
use crate::util::said::shown;

pub use kind::EngineKind;
pub use limits::{Access, Limits};
pub use profile::{EngineProfile, profile_of};

pub fn transcript_parser(engine: &str) -> Option<Box<dyn parse::LineParser + Send>> {
    profile_of(engine).and_then(|p| p.parser).map(|make| make())
}

pub const INTERNAL_MARKER: &str = "[nier-internal]";
pub const STOP_CUT: &str = "connection_cut";
/// What Claude Code writes when the person stops it.
pub const INTERRUPT_NOTICE: &str = "[Request interrupted by user";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub at: i64,
    pub error: String,
}

/// Claude Code writes no turn end line after an answer that was cut.
pub fn is_cut(kind: &EngineEventKind) -> bool {
    matches!(kind, EngineEventKind::Cut { .. }) || matches!(kind, EngineEventKind::AssistantText { stop_reason: Some(r), .. } if r == STOP_CUT)
}
// Starts with "<" on purpose: a permission judge can tell a message starting with "<" from words the person typed.
pub const APP_LABEL: &str = "<nier-app>Sent by the Nier app, not typed by the person.</nier-app>";

pub const DIALOG_OPEN: &str = shown!("a question is open in the agent's terminal; answer it first");

/// Claude Code turns a pasted tab into four spaces and drops a typed one, so Nier types a tab as four spaces and an echo is compared with tabs read so.
pub const TAB: &str = "    ";

pub fn from_app(text: &str) -> String {
    format!("{APP_LABEL}\n{text}")
}

pub fn without_app_label(text: &str) -> &str {
    let t = text.trim_start();
    t.strip_prefix(APP_LABEL).map(str::trim_start).unwrap_or(t)
}

pub fn is_app_message(body: &serde_json::Value) -> bool {
    ["sent_text", "text"].iter().any(|k| body.get(k).and_then(serde_json::Value::as_str).is_some_and(|t| t.trim_start().starts_with(APP_LABEL)))
}

pub fn is_internal(text: &str) -> bool {
    without_app_label(text).starts_with(INTERNAL_MARKER)
}

pub fn context_window(engine: &str, model: &str) -> i64 {
    match profile_of(engine) {
        Some(p) => (p.context_window)(model),
        None => profile::fallback_window(model),
    }
}

pub fn capabilities_of(engine: &str) -> &'static [&'static str] {
    profile_of(engine).map_or(&[], |p| p.capabilities)
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("engine: {0}")]
    Failed(String),
    #[error("no such worker: {0}")]
    NoWorker(String),
    #[error("worker produced no transcript (trust dialog or crash)")]
    StartBlocked,
    #[error("the worker's Claude Code showed no input box within {0} s")]
    NotReady(u64),
    #[error("handoff file was not written")]
    HandoffMissing,
    #[error("the sandbox asked is not in force: {0}")]
    NoSandbox(String),
    #[error("signed out: {0}")]
    SignedOut(String),
}

pub type EngineResult<T> = Result<T, EngineError>;

#[derive(Clone, Debug, Default)]
pub struct WorkerSpec {
    pub name: String,
    pub cwd: PathBuf,
    pub model: String,
    pub effort: Option<String>,
    pub perm_mode: String,
    pub env: Vec<(String, String)>,
    pub settings_dir: PathBuf,
    pub bootstrap: Option<String>,
    pub rules: Option<String>,
    pub extra_dirs: Vec<PathBuf>,
    pub allow_rules: Vec<String>,
    pub resume: Option<Resume>,
    pub ephemeral: bool,
    /// Rules refused to this worker, which also writes files only in its working directories.
    pub confine: Option<Vec<String>>,
    /// `None` for a conversation.
    pub limits: Option<Limits>,
}

pub const RULES_FILE: &str = "rules.md";

impl WorkerSpec {
    /// Writes the rules text in the worker's folder, readable by its owner only; the path to hand the engine.
    pub fn write_rules(&self) -> EngineResult<Option<PathBuf>> {
        let Some(text) = &self.rules else { return Ok(None) };
        let path = self.settings_dir.join(RULES_FILE);
        std::fs::create_dir_all(&self.settings_dir).and_then(|()| crate::platform::files::write_private(&path, text.as_bytes())).map_err(|e| EngineError::Failed(format!("{}: {e}", path.display())))?;
        Ok(Some(path))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    pub session: String,
    pub fork: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    CtrlB,
    Enter,
    PlanChoice(u8),
    ClearInput(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputBox {
    Unreadable,
    Hidden,
    Dialog,
    Busy,
    Text(String),
}

/// Why the screen is not read as a question dialog, in codes that carry none of its text.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogMiss {
    pub reason: &'static str,
    pub footer: String,
}

impl DialogMiss {
    pub fn bare(reason: &'static str) -> Self {
        Self { reason, footer: "none".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerHandle {
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailKind {
    NotInstalled,
    SignedOut,
    Quota,
    ModelUnknown,
    NoSandbox,
    NeededAnswer,
    StartFailed,
    Interrupted,
    Other,
}

pub fn fail_kind_of_start(error: &EngineError) -> FailKind {
    match error {
        EngineError::Failed(_) | EngineError::NoWorker(_) | EngineError::StartBlocked | EngineError::NotReady(_) => FailKind::StartFailed,
        EngineError::NoSandbox(_) => FailKind::NoSandbox,
        EngineError::SignedOut(_) => FailKind::SignedOut,
        EngineError::HandoffMissing => FailKind::Other,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeterWindow {
    pub minutes: i64,
    pub used_pct: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EngineEventKind {
    UserText { text: String },
    HarnessText { text: String },
    AssistantText { text: String, message_id: Option<String>, stop_reason: Option<String> },
    ToolCall { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, content: String, is_error: bool },
    ShellOutput { stdout: String, stderr: String, cwd: Option<String> },
    Usage { model: String, input: i64, cache_write: i64, cache_read: i64, output: i64, message_id: String },
    /// What the engine says of the account's plan and limits; never written as an event.
    Limits { plan: Option<String>, windows: Vec<MeterWindow> },
    Compacted,
    TurnEnd,
    Notice { text: String },
    Failed { kind: FailKind, text: String },
    /// The engine says in `text` that its last answer was cut, where no answer of its own carries `STOP_CUT`.
    Cut { text: String },
    ContextWindow { tokens: i64 },
    /// The percentage the engine shows on its own screen; None when it shows none or Nier cannot know it.
    ContextPercent { percent: Option<f64> },
    ContextUsed { tokens: i64 },
    Skills { list: Vec<(String, String)> },
    Unknown { kind: String },
    Unreadable { message: String },
    CatchUp { restore_until: u64, until: u64 },
    Followed { offset: u64 },
    CaughtUp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineEvent {
    pub uuid: Option<String>,
    pub ts: Option<i64>,
    pub kind: EngineEventKind,
}

impl EngineEvent {
    pub fn new(uuid: impl Into<Option<String>>, kind: EngineEventKind) -> Self {
        Self { uuid: uuid.into(), ts: None, kind }
    }
}

pub fn handoff_prompt(path: &Path) -> String {
    format!(
        "{APP_LABEL}\n{INTERNAL_MARKER} handoff. Write a handoff of this conversation to {} now: what was asked, what is done, \
         each request of the user that is not finished with where it stands and its progress from 0 to 5, \
         the next exact step, open questions and decisions, under 3 KB. Then reply with the single word: saved.",
        path.display()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextRead {
    pub model: String,
    pub tokens: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRead {
    pub context: ContextRead,
    pub last_ts: Option<i64>,
}

/// What an engine said it applied when it started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// The permission profile it took that was not the one asked.
    pub managed_profile: Option<String>,
    pub network: Option<bool>,
}

#[async_trait]
pub trait Engine: Send + Sync {
    fn capabilities(&self, engine: &str) -> &'static [&'static str] {
        capabilities_of(engine)
    }
    fn has(&self, engine: &str, capability: &str) -> bool {
        self.capabilities(engine).contains(&capability)
    }
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle>;
    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle>;
    /// `last_stored` is the source uuid of the last event of the thread already in the database: where an engine with no saved read position resumes.
    async fn attach_from(&self, name: &str, cwd: &Path, session_id: Option<&str>, _last_stored: Option<&str>) -> EngineResult<WorkerHandle> {
        self.attach(name, cwd, session_id).await
    }
    /// The pump has stored every event before `offset`; the engine may save it as its read position.
    async fn followed(&self, _handle: &WorkerHandle, _offset: u64) {}
    /// Text for the agent; where a dialog can hide the box, it waits for the dialog to close.
    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()>;
    /// Whether a message the engine took still waits for its answer: a turn's end then does not end a sub-agent.
    async fn working(&self, _handle: &WorkerHandle) -> bool {
        false
    }
    async fn dialog_closed(&self, _handle: &WorkerHandle) -> EngineResult<()> {
        Ok(())
    }
    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>>;
    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()>;
    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()>;
    async fn interrupt(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.press(handle, Key::Escape).await
    }
    async fn input_box(&self, _handle: &WorkerHandle) -> InputBox {
        InputBox::Unreadable
    }
    /// The assistant text drawn above an open question dialog, empty when it has none, or why no dialog is seen.
    async fn dialog_text(&self, _handle: &WorkerHandle) -> EngineResult<Result<String, DialogMiss>> {
        Ok(Err(DialogMiss::bare("engine_has_no_dialog")))
    }
    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()>;
    async fn alive(&self, handle: &WorkerHandle) -> bool;
    async fn session_id(&self, handle: &WorkerHandle) -> Option<String>;
    /// `None` from an engine that says nothing about it.
    async fn applied(&self, _handle: &WorkerHandle) -> Option<Applied> {
        None
    }
    /// The process at the root of what the worker runs, where the engine knows it.
    async fn process(&self, _handle: &WorkerHandle) -> Option<u32> {
        None
    }
    async fn context(&self, _handle: &WorkerHandle, _cwd: &Path) -> Option<ContextRead> {
        None
    }
    async fn session_read(&self, _engine: &str, _session: &str, _cwd: &Path) -> Option<SessionRead> {
        None
    }
    async fn live_names(&self) -> Vec<String>;
    async fn kill(&self, name: &str) -> EngineResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_that_did_not_happen_is_a_failed_start_and_nothing_more_is_guessed() {
        for error in [EngineError::Failed("x".into()), EngineError::NoWorker("w".into()), EngineError::StartBlocked, EngineError::NotReady(3)] {
            assert_eq!(fail_kind_of_start(&error), FailKind::StartFailed, "{error}");
        }
        assert_eq!(fail_kind_of_start(&EngineError::HandoffMissing), FailKind::Other);
        assert_eq!(fail_kind_of_start(&EngineError::NoSandbox("x".into())), FailKind::NoSandbox);
        assert_eq!(fail_kind_of_start(&EngineError::SignedOut("x".into())), FailKind::SignedOut);
        assert_eq!(serde_json::to_value(FailKind::ModelUnknown).unwrap(), serde_json::json!("model_unknown"));
    }

    #[test]
    fn wrappers_keep_their_fallbacks() {
        assert!(transcript_parser("claude-code").is_some() && transcript_parser("pi").is_some() && transcript_parser("codex").is_some());
        assert!(transcript_parser("agy").is_none() && transcript_parser("unknown").is_none());
        assert_eq!(context_window("agy", "m"), 1_048_576);
        assert_eq!(context_window("pi", "m"), 200_000);
        assert_eq!(context_window("codex", "m[1m]"), 1_000_000);
        assert_eq!(context_window("unknown", "m"), 200_000);
        assert_eq!(context_window("unknown", "m[1m]"), 1_000_000);
        assert!(capabilities_of("unknown").is_empty());
        let background: Vec<bool> = ["claude-code", "pi", "codex", "agy", "unknown"].iter().map(|e| capabilities_of(e).contains(&"background")).collect();
        assert_eq!(background, [true, false, false, false, false]);
        assert!(capabilities_of("claude-code").contains(&"fork") && capabilities_of("agy").contains(&"compact") && capabilities_of("pi").contains(&"steer") && capabilities_of("codex").contains(&"resume"));
    }
}
