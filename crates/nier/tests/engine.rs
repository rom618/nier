mod common;

use nier::engine::claude_code::tmux::{FakeTmux, shell_quote};
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::engine::{Engine, EngineEventKind, WorkerSpec};
use serde_json::json;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

fn config(dir: &std::path::Path) -> AdapterConfig {
    let mut c = AdapterConfig::new("claude".into(), dir.join("projects"), dir.join("workers"), "/opt/nier bin/nier".into(), dir.join("sock"));
    c.poll = Duration::from_millis(20);
    c.paste_delay = Duration::from_millis(0);
    c.box_wait = Duration::from_millis(400);
    c.box_settle = Duration::from_millis(100);
    c.ready_wait = Duration::from_millis(500);
    c.stop_grace = Duration::from_millis(50);
    c.handoff_wait = Duration::from_millis(300);
    c.deny_rules = vec!["Read(//secret/agent-key)".into(), "Bash(*/secret/agent-key*)".into()];
    c
}

fn spec(dir: &std::path::Path, bootstrap: Option<&str>) -> WorkerSpec {
    WorkerSpec {
        effort: None,
        name: "nier-7".into(),
        cwd: dir.join("cwd"),
        model: "haiku".into(),
        perm_mode: "auto".into(),
        env: vec![("NIER_WORKER_TOKEN".into(), "tok".into())],
        settings_dir: dir.join("w7"),
        bootstrap: bootstrap.map(String::from),
        extra_dirs: vec![dir.join("scratch")],
        allow_rules: vec![],
        resume: None,
        ..Default::default()
    }
}

fn session_of_command(tmux: &FakeTmux) -> Option<String> {
    let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session")?;
    let command = call.args.last()?.clone();
    let mut words = command.split(' ');
    words.position(|w| w == "--session-id")?;
    words.next().map(str::to_string)
}

async fn session_soon(tmux: &FakeTmux) -> String {
    for _ in 0..200 {
        if let Some(id) = session_of_command(tmux) {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no new-session with --session-id: {:?}", tmux.calls());
}

fn transcript_soon(dir: &std::path::Path, spec: &WorkerSpec, tmux: &Arc<FakeTmux>) {
    let project = nier::engine::claude_code::transcript::project_dir(&dir.join("projects"), &spec.cwd);
    std::fs::create_dir_all(&project).unwrap();
    let tmux = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        std::fs::write(project.join(format!("{id}.jsonl")), "{\"type\":\"mode\"}\n").unwrap();
    });
}

#[tokio::test]
async fn start_without_transcript_is_blocked_and_nothing_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let err = engine.start(spec(dir.path(), Some("[nier-internal] boot"))).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked));
    assert!(tmux.calls().iter().all(|c| c.args[0] != "load-buffer" && c.args[0] != "paste-buffer" && c.args[0] != "send-keys"));
    assert!(tmux.sessions().is_empty());
}

#[tokio::test]
async fn start_builds_command_pastes_bootstrap_and_tails_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let boot = nier::engine::from_app("[nier-internal] boot\nline two");
    let s = spec(dir.path(), Some(&boot));
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &s.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("old.jsonl"), "{\"type\":\"user\",\"uuid\":\"old\",\"message\":{\"content\":\"old\"}}\n").unwrap();

    let project2 = project.clone();
    let tmux2 = tmux.clone();
    let writer = tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut f = std::fs::File::create(project2.join(format!("{id}.jsonl"))).unwrap();
        writeln!(f, "{}", json!({"type": "mode", "mode": "x"})).unwrap();
        writeln!(f, "{}", json!({"type": "user", "uuid": "u1", "message": {"content": "hi"}})).unwrap();
        writeln!(f, "{}", json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "model": "haiku", "content": [{"type": "text", "text": "yo"}], "usage": {"output_tokens": 2}}})).unwrap();
    });

    let handle = engine.start(s).await.unwrap();
    writer.await.unwrap();
    let id = session_of_command(&tmux).unwrap();
    assert_eq!(engine.session_id(&handle).await, Some(id.clone()));
    assert!(tmux.calls()[0].args.last().unwrap().ends_with(&format!("--session-id {id}")));
    let mut rx = engine.events(&handle).await.unwrap();
    let mut kinds = Vec::new();
    for _ in 0..3 {
        kinds.push(tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind);
    }
    assert!(matches!(kinds[0], EngineEventKind::UserText { .. }));
    assert!(matches!(kinds[1], EngineEventKind::AssistantText { .. }));
    assert!(matches!(kinds[2], EngineEventKind::Usage { .. }));

    let calls: Vec<_> = tmux.calls().into_iter().filter(|c| c.args[0] != "capture-pane").collect();
    let new = &calls[0].args;
    assert_eq!(new[0], "new-session");
    assert!(new.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
    assert!(new.windows(2).any(|w| w == ["-e", "CACHE_KEEPALIVE_DISABLE=1"]));
    let command = new.last().unwrap();
    assert!(command.starts_with("claude --settings ") && !command.contains("--append-system-prompt"));
    assert!(command.contains("--model haiku --permission-mode auto --add-dir "));
    assert!(command.contains(&format!("{}scratch", std::path::MAIN_SEPARATOR)));
    let settings = std::fs::read_to_string(dir.path().join("w7/settings.json")).unwrap();
    assert!(settings.contains("Write(//") && settings.contains("/handoffs/**"), "{settings}");
    assert!(settings.contains("PermissionRequest") && settings.contains("'/opt/nier bin/nier' hook permission") && settings.contains("86400"));
    let parsed: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(parsed["permissions"]["deny"], json!(["Read(//secret/agent-key)", "Bash(*/secret/agent-key*)"]));
    let mcp = std::fs::read_to_string(dir.path().join("w7/mcp.json")).unwrap();
    assert!(mcp.contains("\"mcp\""));

    assert_eq!(calls[1].args[0], "load-buffer");
    assert_eq!(calls[1].stdin.as_deref(), Some(boot.as_str()));
    assert_eq!(calls[2].args[0], "paste-buffer");
    assert!(calls[2].args.contains(&"-p".to_string()));
    assert_eq!(calls[3].args, ["send-keys", "-t", "=nier-7:", "Enter"]);
}

#[tokio::test]
async fn send_only_pastes_then_enter_and_interrupt_is_escape() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.send(&handle, "q").await.unwrap();
    engine.interrupt(&handle).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0][3], "Enter");
    assert_eq!(keys[1][3], "Escape");
    assert!(tmux.calls().iter().all(|c| c.args[0] != "send-keys" || c.args[3] == "Enter" || c.args[3] == "Escape"));
}

#[tokio::test]
async fn the_persons_multiline_text_is_typed_with_ctrl_j_and_nier_text_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    let before = tmux.calls().len();
    engine.send(&handle, &nier::engine::from_app("Question #3 was: \"Delete it?\"")).await.unwrap();
    engine.send(&handle, "- yes\n\tthe old one too").await.unwrap();
    let calls: Vec<Vec<String>> = tmux.calls()[before..].iter().filter(|c| c.args[0] != "capture-pane").map(|c| c.args.clone()).collect();
    let target = calls[1][calls[1].len() - 1].clone();
    let keys = |k: &[&str]| -> Vec<String> { ["send-keys", "-t", target.as_str()].iter().chain(k).map(|s| s.to_string()).collect() };
    assert_eq!(calls[0][0], "load-buffer", "Nier's labelled text is pasted");
    assert_eq!(calls[1][0], "paste-buffer");
    assert_eq!(calls[2], keys(&["Enter"]));
    assert_eq!(calls[3..], [keys(&["-l", "--", "- yes"]), keys(&["C-j"]), keys(&["-l", "--", "    the old one too"]), keys(&["Enter"])], "the person's lines are typed, joined by Ctrl+J, then submitted once");
}

#[tokio::test]
async fn a_control_key_in_pasted_or_typed_text_is_removed_so_it_presses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.send(&handle, &nier::engine::from_app("Topic a\u{1b}[201~\u{1b}[Z\u{15}!id\tok")).await.unwrap();
    let pasted: Vec<String> = tmux.calls().into_iter().filter_map(|c| c.stdin).collect();
    assert_eq!(pasted, [nier::engine::from_app("Topic a[201~[Z!id\tok")]);
    engine.send(&handle, "one\u{1b}\ntwo\u{3}").await.unwrap();
    assert!(tmux.calls().iter().all(|c| c.args.iter().all(|a| !a.contains(['\u{1b}', '\u{3}']))));
}

const BOX: &str = "────────────\n❯ \n────────────\n  ⏸ manual mode on\n";
const DIALOG: &str = " Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n esc to cancel · tab to amend · esc to cancel\n";
const LONG: &str = "The colour. I would start with a plain blue page.\n\nYour pages keep the same address.\nThe other page needs one more look.\n\nQuestion #1 was: \"Which colour?\"";

async fn typing_rig(dir: &std::path::Path) -> (Arc<FakeTmux>, ClaudeCodeEngine, nier::engine::WorkerHandle) {
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir));
    let sp = spec(dir, None);
    transcript_soon(dir, &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    tmux.set_pane(BOX);
    (tmux, engine, handle)
}

fn keys_sent(tmux: &FakeTmux, key: &str) -> usize {
    tmux.calls().iter().filter(|c| c.args[0] == "send-keys" && c.args[3] == key).count()
}

/// What the box held when each Enter was pressed.
fn submitted(tmux: &FakeTmux) -> Vec<String> {
    let mut held = String::new();
    let mut out = Vec::new();
    for c in tmux.calls().iter().filter(|c| c.args[0] == "send-keys") {
        match c.args[3].as_str() {
            "-l" => held.push_str(c.args.last().unwrap()),
            "C-j" => held.push('\n'),
            "C-u" => held.clear(),
            "Enter" => out.push(std::mem::take(&mut held)),
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn a_message_whose_first_lines_were_lost_is_typed_again_before_its_only_enter() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    tmux.lose_typing(4);
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!(keys_sent(&tmux, "Enter"), 1);
    assert_eq!(keys_sent(&tmux, "C-u"), 1, "the cut text is cleared once, in one call");
    assert_eq!(submitted(&tmux), [LONG]);
}

#[tokio::test]
async fn a_half_drawn_screen_neither_starts_the_typing_nor_hides_a_cut_message() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    tmux.flicker();
    tmux.lose_typing(4);
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!((submitted(&tmux), keys_sent(&tmux, "C-u"), keys_sent(&tmux, "Enter")), (vec![LONG.to_string()], 1, 1));
}

#[tokio::test]
async fn a_whole_message_is_typed_once_and_text_already_in_the_box_is_never_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!((submitted(&tmux), keys_sent(&tmux, "C-u")), (vec![LONG.to_string()], 0));
    tmux.set_pane(&BOX.replace("❯ ", "❯ a draft"));
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!((submitted(&tmux).len(), keys_sent(&tmux, "C-u")), (2, 0));
}

#[tokio::test]
async fn nothing_is_typed_until_a_permission_dialog_has_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    tmux.set_pane(DIALOG);
    let seen = tmux.clone();
    let closing = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let typed = keys_sent(&seen, "-l");
        seen.set_pane(BOX);
        typed
    });
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!(closing.await.unwrap(), 0);
    assert_eq!(submitted(&tmux), [LONG]);
}

#[tokio::test]
async fn a_dialog_that_opens_while_typing_gets_no_key_and_the_cut_message_is_typed_again_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    let opening = tmux.clone();
    tokio::spawn(async move {
        while keys_sent(&opening, "-l") == 0 {
            tokio::task::yield_now().await;
        }
        opening.set_pane(DIALOG);
        tokio::time::sleep(Duration::from_millis(900)).await;
        opening.set_pane(BOX);
    });
    tmux.lose_typing(1);
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!(tmux.on_dialog(), Vec::<String>::new());
    assert_eq!((submitted(&tmux), keys_sent(&tmux, "C-u")), (vec![LONG.to_string()], 1));
}

#[tokio::test]
async fn a_message_waits_for_a_dialog_open_longer_than_ten_seconds_and_goes_once() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.box_wait = Duration::from_secs(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg);
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    tmux.set_pane(DIALOG);
    let closing = tmux.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(11)).await;
        closing.set_pane(BOX);
    });
    engine.send(&handle, LONG).await.unwrap();
    assert_eq!(tmux.on_dialog(), Vec::<String>::new());
    assert_eq!(submitted(&tmux), [LONG]);
}

#[tokio::test]
async fn a_dialog_that_never_closes_gets_nothing_from_any_path_but_the_escape_of_an_interrupt() {
    use nier::engine::{EngineError, Key};
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    tmux.set_pane(DIALOG);
    for text in [LONG, "1", "/compact", "!ls", &nier::engine::from_app("a note")] {
        assert!(tokio::time::timeout(Duration::from_millis(600), engine.send(&handle, text)).await.is_err(), "{text} waits");
    }
    for key in [Key::Enter, Key::CtrlB, Key::ClearInput(4), Key::PlanChoice(1)] {
        assert!(engine.press(&handle, key).await.is_err(), "{key:?}");
    }
    assert!(matches!(engine.request_handoff(&handle, &dir.path().join("handoffs/h.md")).await, Err(EngineError::HandoffMissing)));
    engine.interrupt(&handle).await.unwrap();
    assert_eq!(keys_sent(&tmux, "Escape"), 1);
    let waiting = engine.send(&handle, LONG);
    let stopping = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        engine.stop(&handle).await.unwrap();
    };
    let (sent, ()) = tokio::join!(waiting, stopping);
    assert!(sent.is_err(), "a stopped worker ends the wait");
    assert_eq!(tmux.on_dialog(), Vec::<String>::new());
    assert!(tmux.calls().iter().all(|c| c.args[0] != "paste-buffer" && (c.args[0] != "send-keys" || c.args[3] == "Escape")));
}

#[tokio::test]
async fn a_start_text_is_not_typed_into_a_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    tmux.set_pane(DIALOG);
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), Some("[nier-internal] boot"));
    transcript_soon(dir.path(), &sp, &tmux);
    assert!(matches!(engine.start(sp).await, Err(nier::engine::EngineError::StartBlocked)));
    assert_eq!(tmux.on_dialog(), Vec::<String>::new());
    assert!(tmux.sessions().is_empty());
}

#[tokio::test]
async fn no_enter_goes_to_a_box_that_stayed_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (tmux, engine, handle) = typing_rig(dir.path()).await;
    tmux.lose_typing(1000);
    assert!(engine.send(&handle, LONG).await.is_err());
    assert_eq!(keys_sent(&tmux, "Enter"), 0);
}

#[tokio::test]
async fn alive_stop_and_orphan_listing() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    tmux.add_session("other-thing");
    assert!(engine.alive(&handle).await);
    assert_eq!(engine.live_names().await, vec!["nier-7".to_string()]);
    engine.stop(&handle).await.unwrap();
    assert!(!engine.alive(&handle).await);
    assert!(tmux.calls().iter().any(|c| c.args[0] == "load-buffer" && c.stdin.as_deref() == Some("/exit")));
}

#[tokio::test]
async fn handoff_waits_for_file_or_fails() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    tmux.set_pane(BOX);
    let path = dir.path().join("handoffs/h1.md");
    let p2 = path.clone();
    let writer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::fs::write(p2, "state").unwrap();
    });
    engine.request_handoff(&handle, &path).await.unwrap();
    writer.await.unwrap();
    let missing = dir.path().join("handoffs/never.md");
    assert!(matches!(engine.request_handoff(&handle, &missing).await, Err(nier::engine::EngineError::HandoffMissing)));
}

#[tokio::test]
async fn session_directory_is_the_ready_signal_and_transcript_may_come_later() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let sp = spec(dir.path(), None);
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(project.join("memory")).unwrap();
    std::fs::write(project.join("0a1b2c3d-aaaa-bbbb-cccc-000000000009.jsonl"), "{\"type\":\"user\",\"uuid\":\"x\",\"message\":{\"content\":\"another session\"}}\n").unwrap();
    let p2 = project.clone();
    let tmux2 = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        std::fs::create_dir_all(p2.join(&id)).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(p2.join(format!("{id}.jsonl")), "{\"type\":\"user\",\"uuid\":\"u1\",\"message\":{\"content\":\"late\"}}\n").unwrap();
    });
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await, session_of_command(&tmux));
    let mut rx = engine.events(&handle).await.unwrap();
    let e = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap();
    assert!(matches!(e.kind, EngineEventKind::UserText { .. }));
}

#[tokio::test]
async fn a_cold_start_without_any_session_file_pastes_once_the_input_box_shows_then_waits_for_the_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let sp = spec(dir.path(), Some("[nier-internal] boot"));
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    let tmux2 = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(tmux2.calls().iter().all(|c| c.args[0] != "paste-buffer"), "nothing is pasted before the input box shows");
        tmux2.set_pane("Claude Code\n────────\n❯ \n────────\n");
        for _ in 0..200 {
            if tmux2.calls().iter().any(|c| c.args[0] == "send-keys") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(format!("{id}.jsonl")), "{\"type\":\"user\",\"uuid\":\"u1\",\"message\":{\"content\":\"[nier-internal] boot\"}}\n").unwrap();
    });
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await, session_of_command(&tmux));
    let calls = tmux.calls();
    let paste = calls.iter().position(|c| c.args[0] == "paste-buffer").unwrap();
    assert!(calls[..paste].iter().any(|c| c.args[0] == "capture-pane"));
}

#[tokio::test]
async fn a_bootstrap_that_never_reaches_the_transcript_blocks_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    tmux.set_pane("────────\n❯ \n────────\n");
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let err = engine.start(spec(dir.path(), Some("[nier-internal] boot"))).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked));
    assert!(tmux.calls().iter().any(|c| c.args[0] == "paste-buffer"));
    assert!(tmux.sessions().is_empty());
}

#[tokio::test]
async fn a_resume_waits_for_the_input_box_before_anything_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.resume_settle = Duration::from_millis(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let mut sp = spec(dir.path(), None);
    sp.resume = Some(nier::engine::Resume { session: "s-old".into(), fork: false });
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("s-old.jsonl"), "{\"type\":\"user\",\"uuid\":\"u0\",\"message\":{\"content\":\"before\"}}\n").unwrap();
    let err = engine.start(sp.clone()).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked), "no input box, no resumed worker");
    assert!(tmux.sessions().is_empty());
    tmux.set_pane("────────\n❯ \n────────\n");
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await.as_deref(), Some("s-old"));
    let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
    assert!(new.args.last().unwrap().contains("--resume s-old"));
}

#[tokio::test]
async fn a_throwaway_without_a_session_to_fork_starts_a_new_one_and_discards_it() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.resume_settle = Duration::from_millis(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let mut sp = spec(dir.path(), Some("route this"));
    sp.ephemeral = true;
    let err = engine.start(sp.clone()).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::NotReady(_)), "no input box, no question pasted: {err}");
    assert!(!tmux.calls().iter().any(|c| c.args[0] == "paste-buffer") && tmux.sessions().is_empty());
    tmux.set_pane("────────\n❯ \n────────\n");
    let handle = engine.start(sp.clone()).await.unwrap();
    let session = engine.session_id(&handle).await.unwrap();
    let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
    let command = new.args.last().unwrap();
    assert!(command.contains(&format!("--session-id {session}")) && command.contains("--tools ''") && !command.contains("--resume"), "{command}");
    assert!(!command.contains("route this") && tmux.calls().iter().any(|c| c.args[0] == "paste-buffer"), "the question is pasted once the input box shows");
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{session}.jsonl")), "{}\n").unwrap();
    engine.stop(&handle).await.unwrap();
    assert!(!project.join(format!("{session}.jsonl")).exists(), "a throwaway session leaves no transcript");
    sp.resume = Some(nier::engine::Resume { session: "s-old".into(), fork: false });
    assert!(engine.start(sp).await.is_err(), "a throwaway never resumes a session in place");
}

fn long_rules() -> String {
    format!("{}the last rule", "a rule of the house\n".repeat(3_000))
}

fn assert_private_rules_file(file: &std::path::Path) {
    assert_eq!(std::fs::read_to_string(file).unwrap(), long_rules());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[tokio::test]
async fn claude_code_gets_a_60_kb_rules_text_as_a_private_file_at_a_start_and_a_resume() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    tmux.set_pane("────────\n❯ \n────────\n");
    let mut cfg = config(dir.path());
    cfg.resume_settle = Duration::from_millis(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let mut sp = spec(dir.path(), None);
    sp.rules = Some(long_rules());
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("s-old.jsonl"), "{}\n").unwrap();
    let file = sp.settings_dir.join("rules.md");
    for resume in [None, Some(nier::engine::Resume { session: "s-old".into(), fork: false })] {
        let resumed = resume.is_some();
        sp.resume = resume;
        let handle = engine.start(sp.clone()).await.unwrap();
        let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
        let command = new.args.last().unwrap();
        assert_eq!(command.contains("--resume s-old"), resumed);
        assert!(command.contains("--append-system-prompt-file ") && command.contains("rules.md"), "{command}");
        assert!(command.len() < 4_000 && !command.contains("a rule of the house"), "{}", command.len());
        assert_private_rules_file(&file);
        engine.stop(&handle).await.unwrap();
        std::fs::remove_file(&file).unwrap();
    }
}

mod pi {
    use super::*;
    use nier::engine::pi::{PiConfig, PiEngine};
    use nier::engine::{Access, Limits, Resume};

    fn pcfg(dir: &std::path::Path) -> PiConfig {
        let mut c = PiConfig::new("pi".into(), dir.join("pi-sessions"), "/opt/nier/bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.paste_delay = Duration::from_millis(0);
        c.ready_wait = Duration::from_millis(300);
        c.settle = Duration::from_millis(10);
        c.stop_grace = Duration::from_millis(50);
        c.handoff_wait = Duration::from_millis(300);
        c.retry_wait = Duration::from_millis(100);
        c
    }

    #[tokio::test]
    async fn a_final_pi_error_ends_the_turn_once_the_session_file_is_quiet() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir.path());
        let engine = PiEngine::new(tmux.clone(), cfg.clone());
        let sp = spec(dir.path(), None);
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let sdir = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &sp.cwd);
        let s2 = sdir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::create_dir_all(&s2).unwrap();
        });
        let handle = engine.start(sp).await.unwrap();
        let id = engine.session_id(&handle).await.unwrap();
        let file = sdir.join(format!("2026-11-30T22-00-00-000Z_{id}.jsonl"));
        let error = json!({"type": "message", "id": "a1", "message": {"role": "assistant", "stopReason": "error", "content": [{"type": "text", "text": "overloaded"}]}});
        std::fs::write(&file, format!("{}\n", error)).unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind;
        assert!(matches!(first, EngineEventKind::AssistantText { .. }));
        let began = std::time::Instant::now();
        let failed = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind;
        assert!(matches!(failed, EngineEventKind::Failed { .. }), "{failed:?}");
        let end = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind;
        assert_eq!(end, EngineEventKind::TurnEnd);
        assert!(began.elapsed() >= Duration::from_millis(50), "{:?}", began.elapsed());
        engine.stop(&handle).await.unwrap();
    }

    #[tokio::test]
    async fn starts_pi_in_tmux_writes_mcp_config_and_tails_the_session_file() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir.path());
        let engine = PiEngine::new(tmux.clone(), cfg.clone());
        let sp = spec(dir.path(), Some("[nier-internal] boot\u{1b}[201~"));
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let sdir = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &sp.cwd);
        let s2 = sdir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::create_dir_all(&s2).unwrap();
        });
        let handle = engine.start(sp.clone()).await.unwrap();
        let id = engine.session_id(&handle).await.unwrap();
        let calls = tmux.calls();
        let cmd = calls[0].args.last().unwrap();
        assert!(cmd.starts_with(&format!("pi --session-id {id} --approve")), "{cmd}");
        assert!(calls[0].args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert!(calls[0].args.windows(2).any(|w| w == ["-e", "NIER_EXE=/opt/nier/bin/nier"]));
        let extension = sp.settings_dir.join("context.ts");
        assert!(cmd.contains(&format!("--approve -e {}", shell_quote(&extension.to_string_lossy()))), "{cmd}");
        assert!(!cmd.contains("--no-extensions"), "{cmd}");
        assert_eq!(std::fs::read_to_string(&extension).unwrap(), include_str!("../src/engine/pi/context.ts"));
        assert!(!sp.cwd.join(".pi/extensions").exists(), "a pi started by this one does not load it");
        assert_eq!(calls[1].stdin.as_deref(), Some("[nier-internal] boot[201~"));
        let mcp = std::fs::read_to_string(sp.cwd.join(".pi/mcp.json")).unwrap();
        assert!(mcp.contains("\"nier\"") && mcp.contains("NIER_WORKER_TOKEN"));

        let file = sdir.join(format!("2026-11-30T22-00-00-000Z_{id}.jsonl"));
        let lines = [
            json!({"type": "session", "version": 3, "id": id}),
            json!({"type": "message", "id": "u1", "timestamp": "2026-11-30T22:00:01.000Z", "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}}),
            json!({"type": "message", "id": "a1", "timestamp": "2026-11-30T22:00:02.000Z", "message": {"role": "assistant", "model": "qwen", "stopReason": "stop", "content": [{"type": "text", "text": "yo"}], "usage": {"input": 1, "output": 2, "cacheRead": 3, "cacheWrite": 4}}}),
        ];
        std::fs::write(&file, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let mut kinds = Vec::new();
        for _ in 0..3 {
            kinds.push(tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind);
        }
        assert!(matches!(kinds[0], EngineEventKind::UserText { .. }));
        assert!(matches!(kinds[1], EngineEventKind::AssistantText { .. }));
        assert!(matches!(kinds[2], EngineEventKind::Usage { .. }));
        engine.interrupt(&handle).await.unwrap();
        assert!(tmux.calls().iter().any(|c| c.args == ["send-keys", "-t", "=nier-7:", "Escape"]));
        engine.stop(&handle).await.unwrap();
        assert!(tmux.calls().iter().any(|c| c.stdin.as_deref() == Some("/quit")));
        assert!(!engine.alive(&handle).await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn following_a_pi_session_starts_no_pi_and_reads_no_context_figure() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = pcfg(dir.path());
        let (bin, ran) = (dir.path().join("pi"), dir.path().join("ran"));
        std::fs::write(&bin, format!("#!/bin/sh\necho \"$@\" >> '{}'\n", ran.display())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        cfg.pi_bin = bin.to_string_lossy().into_owned();
        let engine = PiEngine::new(Arc::new(FakeTmux::default()), cfg.clone());
        let cwd = dir.path().join("cwd");
        let sdir = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &cwd);
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&sdir).unwrap();
        let answer = json!({"type": "message", "id": "a1", "message": {"role": "assistant", "provider": "p", "model": "one", "stopReason": "stop", "content": [{"type": "text", "text": "yo"}], "usage": {"totalTokens": 255_616}}});
        std::fs::write(sdir.join("2026-11-30T22-00-00-000Z_s1.jsonl"), format!("{answer}\n")).unwrap();
        let handle = engine.attach("nier-pi-7", &cwd, Some("s1")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let mut kinds = Vec::new();
        while let Ok(Some(e)) = tokio::time::timeout(Duration::from_millis(400), rx.recv()).await {
            kinds.push(e.kind);
        }
        assert!(kinds.iter().any(|k| matches!(k, EngineEventKind::Usage { .. })), "{kinds:?}");
        assert!(!kinds.iter().any(|k| matches!(k, EngineEventKind::ContextUsed { .. } | EngineEventKind::ContextWindow { .. } | EngineEventKind::ContextPercent { .. })), "{kinds:?}");
        assert!(!ran.exists(), "nothing asks pi for its models");
    }

    fn child(dir: &std::path::Path, access: Access, bootstrap: Option<&str>) -> WorkerSpec {
        let limits = Limits { access, network: access == Access::Full, writable: Vec::new(), deny_read: Vec::new(), managed: false };
        WorkerSpec { name: "nier-pi-sub-3".into(), env: Vec::new(), limits: Some(limits), ..spec(dir, bootstrap) }
    }

    /// The engine, and the folder of the session files of `spec`, already there: a start waits `settle` only.
    fn ready(dir: &std::path::Path, spec: &WorkerSpec) -> (Arc<FakeTmux>, PiEngine, std::path::PathBuf) {
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir);
        let sessions = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &spec.cwd);
        std::fs::create_dir_all(&spec.cwd).unwrap();
        std::fs::create_dir_all(&sessions).unwrap();
        (tmux.clone(), PiEngine::new(tmux, cfg), sessions)
    }

    fn line(id: &str, role: &str, text: &str) -> String {
        format!("{}\n", json!({"type": "message", "id": id, "message": {"role": role, "stopReason": "stop", "content": [{"type": "text", "text": text}]}}))
    }

    async fn heard(rx: &mut tokio::sync::mpsc::Receiver<nier::engine::EngineEvent>) -> Vec<String> {
        let mut said = Vec::new();
        while let Ok(Some(e)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
            said.push(match e.kind {
                EngineEventKind::UserText { text } | EngineEventKind::AssistantText { text, .. } => text,
                EngineEventKind::TurnEnd => "end".into(),
                other => format!("{other:?}"),
            });
        }
        said
    }

    #[tokio::test]
    async fn a_pi_sub_agent_has_no_mcp_server_and_a_reading_one_names_its_folders() {
        for access in [Access::Read, Access::Full] {
            let dir = tempfile::tempdir().unwrap();
            let sp = child(dir.path(), access, Some("look around"));
            let (tmux, engine, _) = ready(dir.path(), &sp);
            let handle = engine.start(sp.clone()).await.unwrap();
            let calls = tmux.calls();
            let command = calls[0].args.last().unwrap();
            assert!(calls.iter().all(|c| c.args[0] != "load-buffer" && c.args[0] != "paste-buffer" && c.args[0] != "send-keys"), "{calls:?}");
            assert_eq!(std::fs::read_to_string(sp.settings_dir.join("prompt.md")).unwrap(), "look around");
            assert!(!sp.cwd.join(".pi").exists(), "no mcp.json is written for a sub-agent");
            assert!(command.contains("--no-mcp"), "{command}");
            assert_eq!(command.contains("--tools read,grep,find,ls"), access == Access::Read, "{command}");
            assert_eq!(command.contains("--no-approve"), access == Access::Read, "{command}");
            let roots = calls[0].args.iter().find_map(|a| a.strip_prefix("NIER_READ_ROOTS="));
            let named = (access == Access::Read).then(|| json!([sp.cwd, dir.path().join("scratch")]).to_string());
            assert_eq!(roots.map(String::from), named);
            engine.stop(&handle).await.unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_first_message_of_a_pi_sub_agent_arrives_whole_as_an_argument() {
        let dir = tempfile::tempdir().unwrap();
        let text = "-- say \"hi\" to 'them'\n$HOME `id` $(id) \\ ; & |\n\n@file /quit !ls";
        let sp = child(dir.path(), Access::Read, Some(text));
        let (tmux, _, _) = ready(dir.path(), &sp);
        let (given, got) = (dir.path().join("given"), dir.path().join("got"));
        let body = format!("for last; do :; done\nprintf '%s' \"$last\" > {}\necho \"$@\" > {}", crate::common::sh_path(&got), crate::common::sh_path(&given));
        let fake = crate::common::fake_program(dir.path(), "pi", &body);
        let mut cfg = pcfg(dir.path());
        cfg.pi_bin = fake.display().to_string();
        let engine = PiEngine::new(tmux.clone(), cfg);
        engine.start(sp.clone()).await.unwrap();
        // tmux hands the one string of the command to a shell.
        let command = tmux.calls()[0].args.last().unwrap().clone();
        assert!(std::process::Command::new("sh").arg("-c").arg(command).status().unwrap().success());
        assert_eq!(std::fs::read_to_string(got).unwrap(), text);
        let given = std::fs::read_to_string(given).unwrap();
        assert!(given.contains("--no-mcp --tools read,grep,find,ls ") && given.contains(" -- -- say "), "{given}");
    }

    #[tokio::test]
    async fn a_resumed_pi_sub_agent_keeps_its_session_and_tells_no_old_turn() {
        let dir = tempfile::tempdir().unwrap();
        let mut sp = child(dir.path(), Access::Read, Some("more"));
        sp.resume = Some(Resume { session: "s-old".into(), fork: false });
        let (tmux, engine, sessions) = ready(dir.path(), &sp);
        let file = sessions.join("2026-11-30T22-00-00-000Z_s-old.jsonl");
        let waiting = json!({"type": "message", "id": "a2", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "500", "content": []}});
        let old = format!("{}{}{waiting}\n", line("u1", "user", "first"), line("a1", "assistant", "one"));
        std::fs::write(&file, &old).unwrap();
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("s-old"));
        assert!(tmux.calls()[0].args.last().unwrap().contains("--session-id s-old "));
        std::fs::write(&file, format!("{old}{}{}", line("u2", "user", "more"), line("a3", "assistant", "two"))).unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        assert_eq!(heard(&mut rx).await, ["more", "two", "end"]);
        engine.stop(&handle).await.unwrap();
    }

    #[tokio::test]
    async fn a_pi_sub_agent_followed_again_is_read_from_the_last_line_stored() {
        let dir = tempfile::tempdir().unwrap();
        let sp = child(dir.path(), Access::Read, None);
        let (_, engine, sessions) = ready(dir.path(), &sp);
        let turns = [line("u1", "user", "first"), line("a1", "assistant", "one"), line("u2", "user", "more")].concat();
        std::fs::write(sessions.join("2026-11-30T22-00-00-000Z_s1.jsonl"), turns).unwrap();
        for (name, stored, told) in [("nier-pi-sub-3", "u2", vec!["more"]), ("nier-pi-sub-3", "usage:a1", vec!["one", "end", "more"]), ("nier-pi-7", "u2", vec!["first", "one", "end", "more"])] {
            let handle = engine.attach_from(name, &sp.cwd, Some("s1"), Some(stored)).await.unwrap();
            let mut rx = engine.events(&handle).await.unwrap();
            assert_eq!(heard(&mut rx).await, told, "{name} {stored}");
        }
        let lost = engine.attach_from("nier-pi-sub-3", &sp.cwd, Some("s1"), Some("gone:failed")).await.unwrap_err();
        assert!(lost.to_string().contains("does not hold the last line stored"), "{lost}");
    }

    #[tokio::test]
    async fn pi_is_given_the_rules_file_after_its_own_append_system_file() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir.path());
        let engine = PiEngine::new(tmux.clone(), cfg.clone());
        let mut sp = spec(dir.path(), None);
        std::fs::create_dir_all(sp.cwd.join(".pi")).unwrap();
        std::fs::create_dir_all(nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &sp.cwd)).unwrap();
        let file = sp.settings_dir.join("rules.md");
        let global = dir.path().join("APPEND_SYSTEM.md");
        let project = sp.cwd.join(".pi").join("APPEND_SYSTEM.md");
        let flag = |path: &std::path::Path| format!("--append-system-prompt {}", path.display());
        for (rules, own) in [(None, None), (Some(long_rules()), None), (Some(long_rules()), Some(&global)), (Some(long_rules()), Some(&project))] {
            if let Some(own) = own {
                std::fs::write(own, "mine").unwrap();
            }
            sp.rules = rules.clone();
            let handle = engine.start(sp.clone()).await.unwrap();
            let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
            let command = new.args.last().unwrap().replace('\'', "");
            assert_eq!(command.matches("--append-system-prompt ").count(), usize::from(rules.is_some()) + usize::from(own.is_some()), "{command}");
            assert!(command.len() < 4_000, "{}", command.len());
            if rules.is_some() {
                let given = own.map(|o| format!("{} {}", flag(o), flag(&file))).unwrap_or_else(|| flag(&file));
                assert!(command.ends_with(&given), "{command}");
                assert_private_rules_file(&file);
            } else {
                assert!(!file.exists());
            }
            engine.stop(&handle).await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_pi_mcp_file_that_is_not_json_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let engine = PiEngine::new(tmux.clone(), pcfg(dir.path()));
        let sp = spec(dir.path(), None);
        std::fs::create_dir_all(sp.cwd.join(".pi")).unwrap();
        std::fs::write(sp.cwd.join(".pi/mcp.json"), "// hand written\n{servers: 1}").unwrap();
        let err = engine.start(sp.clone()).await.unwrap_err();
        assert!(err.to_string().contains("mcp.json is not a JSON object") && err.to_string().contains("does not overwrite"), "{err}");
        assert_eq!(std::fs::read_to_string(sp.cwd.join(".pi/mcp.json")).unwrap(), "// hand written\n{servers: 1}");
        assert!(tmux.calls().is_empty());
    }

    #[tokio::test]
    async fn start_without_a_session_directory_is_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let engine = PiEngine::new(tmux.clone(), pcfg(dir.path()));
        let sp = spec(dir.path(), Some("[nier-internal] boot"));
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let err = engine.start(sp).await.unwrap_err();
        assert!(matches!(err, nier::engine::EngineError::StartBlocked));
        assert!(tmux.calls().iter().all(|c| c.args[0] != "paste-buffer"));
        assert!(tmux.sessions().is_empty());
    }
}

#[tokio::test]
async fn ctrl_b_is_sent_as_tmux_c_b() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.press(&handle, nier::engine::Key::CtrlB).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), nier::engine::claude_code::adapter::CTRL_B_PRESSES);
    assert!(keys.iter().all(|k| k[3] == "C-b"));
}

#[tokio::test]
async fn enter_is_one_bare_tmux_enter_and_the_box_is_read_from_the_pane() {
    use nier::engine::InputBox;
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.press(&handle, nier::engine::Key::Enter).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0][3], "Enter");
    tmux.set_pane("────────\n❯ typed but not sent\n────────\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Text("typed but not sent".into()));
    tmux.set_pane("────────\n❯ \n────────\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Text(String::new()));
    tmux.set_pane("Do you want to proceed?\n❯ 1. Yes\n  2. No\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Hidden);
}

#[cfg(unix)]
mod codex {
    use nier::engine::claude_code::tmux::FakeTmux;
    use nier::engine::codex::{CodexConfig, CodexEngine};
    use nier::engine::{Access, Engine, EngineError, EngineEvent, EngineEventKind, Key, Limits, Resume, WorkerSpec};
    use serde_json::{Value, json};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncBufReadExt;

    type Lines = Arc<Mutex<Vec<Value>>>;

    fn config(dir: &Path) -> CodexConfig {
        let mut c = CodexConfig::new("codex".into(), dir.to_path_buf(), "/opt/nier bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.ready_wait = Duration::from_millis(600);
        c.handoff_wait = Duration::from_millis(300);
        c.codex_bin = person(dir, None);
        c
    }

    /// An installed Codex whose `config.toml` holds `own` developer instructions.
    fn person(dir: &Path, own: Option<&str>) -> String {
        std::fs::write(dir.join("config.json"), format!("{}\n", json!({"id": 2, "result": {"config": {"developer_instructions": own}}}))).unwrap();
        let at = crate::common::sh_path(dir);
        let body = format!(
            r#"[ "$1 $2 $3" = "app-server --listen stdio://" ] || exit 2
while read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{{"id":1,"result":{{}}}}' ;;
    *'"method":"config/read"'*) echo "$line" >> {at}/config-reads; cat {at}/config.json ;;
  esac
done"#
        );
        crate::common::fake_program(dir, "codex", &body).display().to_string()
    }

    fn spec(dir: &Path, resume: Option<&str>) -> WorkerSpec {
        WorkerSpec {
            effort: Some("high".into()),
            name: "nier-codex-7".into(),
            cwd: dir.join("cwd"),
            model: "astra".into(),
            perm_mode: "auto".into(),
            env: vec![("NIER_WORKER_TOKEN".into(), "tok".into())],
            settings_dir: dir.join("7"),
            bootstrap: None,
            extra_dirs: vec![],
            allow_rules: vec![],
            resume: resume.map(|s| Resume { session: s.into(), fork: false }),
            ..Default::default()
        }
    }

    fn mkfifo(path: &Path) {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    fn append(path: &Path, v: &Value) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{v}").unwrap();
    }

    fn read_input(fifo: PathBuf, out: PathBuf, answer: Option<Value>, lines: Lines) {
        let (receiver, writer) = crate::common::fifo_reader(&fifo);
        tokio::spawn(async move {
            let _writer = writer;
            let mut reader = tokio::io::BufReader::new(receiver).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                let is_start = v["id"] == 2;
                if v["method"] == "thread/inject_items" {
                    append(&out, &json!({"id": v["id"], "result": {}}));
                }
                lines.lock().unwrap().push(v);
                if is_start && let Some(a) = &answer {
                    append(&out, a);
                }
            }
        });
    }

    fn fake_server(dir: &Path, tmux: &Arc<FakeTmux>, answer: Option<Value>) -> Lines {
        let lines: Lines = Arc::default();
        let (tmux, l, fifo, out) = (tmux.clone(), lines.clone(), dir.join("7/in"), dir.join("7/out.jsonl"));
        tokio::spawn(async move {
            while !tmux.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            mkfifo(&fifo);
            read_input(fifo, out, answer, l);
        });
        lines
    }

    fn started(session: &str) -> Value {
        json!({"id": 2, "result": {"thread": {"id": session, "status": {"type": "idle"}}, "model": "gpt-6-astra", "modelProvider": "ccflare", "reasoningEffort": "high"}})
    }

    /// What Nier writes, without the two reads of the account, which have a test of their own.
    fn told(lines: &Lines) -> Vec<Value> {
        lines.lock().unwrap().iter().filter(|v| !v["method"].as_str().is_some_and(|m| m.starts_with("account/"))).cloned().collect()
    }

    async fn wait_lines(lines: &Lines, n: usize) -> Vec<Value> {
        for _ in 0..300 {
            if told(lines).len() >= n {
                return told(lines);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} lines, got {:?}", lines.lock().unwrap());
    }

    async fn next_raw(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("event in time").expect("channel open")
    }

    async fn next(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        loop {
            let e = next_raw(rx).await;
            if !matches!(e.kind, EngineEventKind::Followed { .. }) {
                return e;
            }
        }
    }

    fn turn_started(turn: &str) -> Value {
        json!({"method": "turn/started", "params": {"threadId": "t1", "turn": {"id": turn, "items": [], "status": "inProgress"}}})
    }

    fn user_item(turn: &str, text: &str) -> Value {
        json!({"method": "item/completed", "params": {"threadId": "t1", "turnId": turn, "completedAtMs": 1, "item": {"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": text, "text_elements": []}]}}})
    }

    #[tokio::test]
    async fn a_cold_start_writes_initialize_then_thread_start_and_reads_the_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.rules = Some(super::long_rules());
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("t1"));
        let l = wait_lines(&lines, 3).await;
        assert_eq!(l[2]["params"]["developerInstructions"], nier(&super::long_rules()));
        assert_eq!((l[0]["id"].clone(), l[0]["method"].as_str()), (json!(1), Some("initialize")));
        assert_eq!(l[0]["params"]["clientInfo"]["name"], "nier");
        let opt_out = l[0]["params"]["capabilities"]["optOutNotificationMethods"].as_array().unwrap();
        assert!(opt_out.iter().any(|m| m == "item/agentMessage/delta") && opt_out.iter().any(|m| m == "remoteControl/status/changed"));
        assert_eq!(l[1], json!({"method": "initialized"}));
        assert_eq!(l[2]["method"], "thread/start");
        assert_eq!(l[2]["params"]["approvalPolicy"], "never");
        assert_eq!(l[2]["params"]["sandbox"], "danger-full-access");
        assert_eq!(l[2]["params"]["model"], "astra");
        assert_eq!(l[2]["params"]["ephemeral"], false);
        assert_eq!(l[2]["params"]["cwd"], dir.path().join("cwd").to_string_lossy().as_ref());
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert_eq!(call.args[3], "nier-codex-7");
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert!(call.args.windows(2).any(|w| w[0] == "-e" && w[1].starts_with("NIER_SOCKET=")));
        let script = call.args.last().unwrap();
        assert!(script.contains("app-server --listen stdio://") && script.contains("exec 3<>"), "{script}");
        assert!(engine.alive(&handle).await);
        assert_eq!(engine.live_names().await, vec!["nier-codex-7".to_string()]);
    }

    fn limited(dir: &Path, resume: Option<&str>) -> WorkerSpec {
        let mut spec = spec(dir, resume);
        spec.env = vec![];
        spec.limits = Some(Limits { access: Access::Read, network: false, writable: vec![], deny_read: vec!["/h/key".into()], managed: false });
        spec
    }

    fn under(profile: &str) -> Value {
        let mut answer = started("t1");
        answer["result"]["activePermissionProfile"] = json!({"id": profile});
        answer
    }

    #[tokio::test]
    async fn a_limited_thread_names_its_profile_on_start_and_on_resume() {
        for (resume, method) in [(None, "thread/start"), (Some("t1"), "thread/resume")] {
            let dir = tempfile::tempdir().unwrap();
            let tmux = Arc::new(FakeTmux::default());
            let lines = fake_server(dir.path(), &tmux, Some(under("nier_sub")));
            let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
            engine.start(limited(dir.path(), resume)).await.unwrap();
            let l = wait_lines(&lines, 3).await;
            assert_eq!(l[0]["params"]["capabilities"]["experimentalApi"], true);
            assert_eq!((l[2]["method"].as_str(), l[2]["params"]["permissions"].as_str()), (Some(method), Some("nier_sub")));
            assert!(l[2]["params"].get("sandbox").is_none());
            let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
            assert!(call.args.last().unwrap().contains(r#"permissions.nier_sub.extends=":read-only""#));
        }
    }

    #[tokio::test]
    async fn a_thread_under_another_profile_than_the_one_asked_is_not_started() {
        let mut silent = started("t1");
        silent["result"]["activePermissionProfile"] = Value::Null;
        for (answer, resume, named) in [(under("managed"), None, "managed"), (under(":danger-full-access"), Some("t1"), ":danger-full-access"), (silent, None, "none")] {
            let dir = tempfile::tempdir().unwrap();
            let tmux = Arc::new(FakeTmux::default());
            fake_server(dir.path(), &tmux, Some(answer));
            let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
            let Err(EngineError::NoSandbox(why)) = engine.start(limited(dir.path(), resume)).await else { panic!("{named}: started") };
            assert!(why.contains(named), "{why}");
            assert!(tmux.sessions().is_empty(), "{named}: its server still runs");
        }
    }

    #[tokio::test]
    async fn a_managed_thread_without_the_managed_profile_is_sent_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(under(":danger-full-access")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let mut managed = limited(dir.path(), None);
        managed.limits = Some(Limits { access: Access::Full, network: true, writable: vec![], deny_read: vec![], managed: true });
        managed.bootstrap = Some("look around".into());
        let Err(EngineError::NoSandbox(why)) = engine.start(managed).await else { panic!("started") };
        assert_eq!(why, "Codex did not apply its managed profile");
        assert!(tmux.sessions().is_empty(), "its server still runs");
        let said = wait_lines(&lines, 3).await;
        assert!(said.iter().all(|l| l["method"] != "turn/start"), "{said:?}");
    }

    #[tokio::test]
    async fn a_start_codex_refuses_for_a_sign_in_is_named_as_signed_out() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"id": 2, "error": {"code": -32000, "message": "unexpected status 401 Unauthorized"}})));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        assert!(matches!(engine.start(spec(dir.path(), None)).await, Err(EngineError::SignedOut(_))));
    }

    #[tokio::test]
    async fn a_start_asks_for_the_account_and_its_limits() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        CodexEngine::new(tmux.clone(), config(dir.path())).start(spec(dir.path(), None)).await.unwrap();
        wait_lines(&lines, 3).await;
        for _ in 0..300 {
            if lines.lock().unwrap().len() >= 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let l = lines.lock().unwrap().clone();
        assert_eq!((l[3]["method"].as_str(), l[4]["method"].as_str(), &l[4]["params"]), (Some("account/read"), Some("account/rateLimits/read"), &json!({"excludeResetCreditDetails": true})));
    }

    #[tokio::test]
    async fn a_resume_writes_thread_resume_with_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("old-session")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), Some("old-session"));
        sp.rules = Some(super::long_rules());
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("old-session"));
        let l = wait_lines(&lines, 3).await;
        assert_eq!(l[2]["params"]["developerInstructions"], nier(&super::long_rules()));
        assert_eq!(l[2]["method"], "thread/resume");
        assert_eq!(l[2]["params"]["threadId"], "old-session");
        assert_eq!(l[2]["params"]["approvalPolicy"], "never");
        assert!(l[2]["params"].get("ephemeral").is_none());
    }

    const OWN: &str = "Answer in French.\n\n  Keep these spaces.  \n";

    fn nier(rules: &str) -> String {
        format!("<nier_rules>\n{rules}\n</nier_rules>")
    }

    fn both(rules: &str) -> String {
        format!("{OWN}\n\n{}", nier(rules))
    }

    fn developer(texts: &[&str]) -> Value {
        let content: Vec<Value> = texts.iter().map(|t| json!({"type": "input_text", "text": t})).collect();
        json!({"type": "message", "role": "developer", "content": content})
    }

    fn recorded(item: Value) -> Value {
        json!({"type": "response_item", "payload": item})
    }

    async fn resume_over(history: &[Value], rules: &str) -> Vec<Value> {
        let dir = tempfile::tempdir().unwrap();
        let rollout = dir.path().join("rollout.jsonl");
        for line in history {
            append(&rollout, line);
        }
        let mut answer = started("old");
        answer["result"]["thread"]["path"] = json!(rollout);
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(answer));
        let mut config = config(dir.path());
        config.codex_bin = person(dir.path(), Some(OWN));
        let engine = CodexEngine::new(tmux.clone(), config);
        let mut sp = spec(dir.path(), Some("old"));
        sp.rules = Some(rules.into());
        sp.bootstrap = Some("go on".into());
        engine.start(sp).await.unwrap();
        for _ in 0..300 {
            let l = told(&lines);
            if l.iter().any(|v| v["method"] == "turn/start") {
                return l;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no turn in {:?}", lines.lock().unwrap());
    }

    fn given_again(lines: &[Value]) -> Option<&Value> {
        lines.iter().find(|v| v["method"] == "thread/inject_items").map(|v| &v["params"])
    }

    #[tokio::test]
    async fn nier_rules_are_added_after_the_persons_own_codex_instructions() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let mut config = config(dir.path());
        config.codex_bin = person(dir.path(), Some(OWN));
        let engine = CodexEngine::new(tmux.clone(), config);
        let mut sp = spec(dir.path(), None);
        sp.rules = Some("R1".into());
        engine.start(sp).await.unwrap();
        let l = wait_lines(&lines, 3).await;
        assert_eq!(l[2]["params"]["developerInstructions"], both("R1"));
        let asked: Value = serde_json::from_str(std::fs::read_to_string(dir.path().join("config-reads")).unwrap().trim()).unwrap();
        assert_eq!(asked["params"]["cwd"], dir.path().join("cwd").to_string_lossy().as_ref());
        assert!(!std::fs::read_to_string(dir.path().join("7/out.jsonl")).unwrap().contains("developer_instructions"), "the person's config stays out of the worker's log");
    }

    #[tokio::test]
    async fn a_resumed_codex_conversation_lacking_them_is_given_both() {
        let l = resume_over(&[recorded(developer(&["R1", "<permissions instructions>\nx"]))], "R1").await;
        let methods: Vec<&str> = l.iter().filter_map(|v| v["method"].as_str()).collect();
        assert_eq!(methods, ["initialize", "initialized", "thread/resume", "thread/inject_items", "turn/start"]);
        assert_eq!(l[2]["params"]["developerInstructions"], both("R1"));
        assert_eq!(given_again(&l).unwrap(), &json!({"threadId": "old", "items": [developer(&[&both("R1")])]}));
    }

    #[tokio::test]
    async fn a_resumed_codex_conversation_holding_them_is_not_given_them_twice() {
        let first = recorded(developer(&[&both("R1"), "<skills_instructions>\nx", "<permissions instructions>\nx"]));
        let hook = recorded(developer(&["what a hook of the person added"]));
        assert_eq!(given_again(&resume_over(&[first.clone(), hook.clone()], "R1").await), None);
        let compacted = json!({"type": "compacted", "payload": {"replacement_history": [developer(&[&both("R1")])]}});
        assert_eq!(given_again(&resume_over(&[compacted, hook], "R1").await), None);
    }

    #[tokio::test]
    async fn changed_rules_reach_a_resumed_codex_conversation() {
        let history = [recorded(developer(&[&both("R1")])), recorded(developer(&[&both("R2")]))];
        for rules in ["R1", "R3"] {
            let l = resume_over(&history, rules).await;
            assert_eq!(given_again(&l).unwrap()["items"][0]["content"][0]["text"], both(rules), "{rules}");
        }
    }

    #[tokio::test]
    async fn an_unreadable_codex_config_stops_the_start_rather_than_replacing_it() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut config = config(dir.path());
        config.codex_bin = crate::common::fake_program(dir.path(), "codex", "exit 1").display().to_string();
        let engine = CodexEngine::new(tmux.clone(), config);
        let mut sp = spec(dir.path(), None);
        sp.rules = Some("R1".into());
        assert!(matches!(engine.start(sp).await, Err(EngineError::Failed(m)) if m.contains("config/read")));
        assert!(tmux.calls().is_empty(), "no worker was started");
    }

    #[tokio::test]
    async fn send_starts_a_turn_steers_a_running_one_compacts_and_interrupts() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let out = dir.path().join("7/out.jsonl");

        engine.send(&handle, "hello").await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["method"], "turn/start");
        assert!(l[3]["id"].as_i64().unwrap() > 1_000_000_000_000);
        assert_eq!(l[3]["params"], json!({"threadId": "t1", "input": [{"type": "text", "text": "hello"}], "model": "astra", "effort": "high"}));

        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { .. }));

        engine.send(&handle, "and also this").await.unwrap();
        let l = wait_lines(&lines, 5).await;
        assert_eq!(l[4]["method"], "turn/steer");
        assert_eq!(l[4]["params"], json!({"threadId": "t1", "expectedTurnId": "turn-a", "input": [{"type": "text", "text": "and also this"}]}));

        engine.send(&handle, "/compact the middle").await.unwrap();
        let l = wait_lines(&lines, 6).await;
        assert_eq!((l[5]["method"].as_str(), &l[5]["params"]), (Some("thread/compact/start"), &json!({"threadId": "t1"})));

        engine.press(&handle, Key::Escape).await.unwrap();
        let l = wait_lines(&lines, 7).await;
        assert_eq!((l[6]["method"].as_str(), &l[6]["params"]), (Some("turn/interrupt"), &json!({"threadId": "t1", "turnId": "turn-a"})));

        engine.send(&handle, "/quit").await.unwrap();
        append(&out, &json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-a", "items": [], "status": "interrupted"}}}));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "[Request interrupted by user]"));
        engine.press(&handle, Key::Escape).await.unwrap();
        engine.send(&handle, "next").await.unwrap();
        let l = wait_lines(&lines, 8).await;
        assert_eq!(l.len(), 8);
        assert_eq!(l[7]["method"], "turn/start");
        assert!(matches!(engine.press(&handle, Key::CtrlB).await, Err(EngineError::Failed(m)) if m.contains("no background")));
    }

    #[tokio::test]
    async fn the_bootstrap_is_the_first_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.bootstrap = Some("[nier-internal] boot".into());
        engine.start(sp).await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert!(l[2]["params"].get("developerInstructions").is_none());
        assert_eq!(l[3]["method"], "turn/start");
        assert_eq!(l[3]["params"]["input"][0]["text"], "[nier-internal] boot");
    }

    #[tokio::test]
    async fn a_server_request_is_declined_with_method_not_found_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        append(&dir.path().join("7/out.jsonl"), &json!({"id": 0, "method": "item/commandExecution/requestApproval", "params": {"threadId": "t1", "turnId": "x", "itemId": "c"}}));
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::Notice { ref text } if text.contains("item/commandExecution/requestApproval") && text.contains("declined")));
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["id"], 0);
        assert_eq!(l[3]["error"]["code"], -32601);
        assert!(l[3]["error"]["message"].as_str().unwrap().contains("item/commandExecution/requestApproval"));
    }

    #[tokio::test]
    async fn no_answer_blocks_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, None);
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(err, EngineError::StartBlocked), "{err}");
        assert!(tmux.sessions().is_empty());
        assert!(tmux.calls().iter().any(|c| c.args[0] == "kill-session"));
        assert_eq!(lines.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn no_answer_with_something_in_err_log_says_what() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let (t2, err_log) = (tmux.clone(), dir.path().join("7/err.log"));
        tokio::spawn(async move {
            while !t2.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            std::fs::write(err_log, "Error: unknown configuration key\n").unwrap();
        });
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("unknown configuration key")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn an_error_answer_fails_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"id": 2, "error": {"code": -32600, "message": "no such model"}})));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("thread/start") && m.contains("no such model")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn attach_after_a_restart_rereads_the_file_and_knows_the_open_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started("t1"));
        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("t1"));
        assert!(engine.alive(&handle).await);
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert_eq!(e.uuid.as_deref(), Some("codex:t1:turn-a:u1:user"));
        engine.send(&handle, "more").await.unwrap();
        let l = wait_lines(&lines, 1).await;
        assert_eq!(l[0]["method"], "turn/steer");
        assert_eq!(l[0]["params"]["expectedTurnId"], "turn-a");
        assert!(tmux.calls().iter().all(|c| c.args[0] != "new-session"));
        assert!(matches!(engine.attach("nier-7", Path::new("/"), Some("t1")).await, Err(EngineError::Failed(_))));
        assert!(matches!(engine.attach("nier-codex-7", Path::new("/"), None).await, Err(EngineError::Failed(_))));
    }

    #[tokio::test]
    async fn attach_after_a_restart_skips_what_was_followed_but_keeps_the_open_turn_and_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());
        append(&out, &started("t1"));
        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        append(&out, &json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-a", "items": [], "status": "completed"}}}));

        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let EngineEventKind::Followed { offset } = next_raw(&mut rx).await.kind else { panic!("no read position after the events") };
        assert_eq!(offset, std::fs::metadata(&out).unwrap().len());
        assert!(!dir.path().join("7/followed").exists(), "the position is saved only when the pump says the events are stored");
        engine.followed(&handle, offset).await;
        assert_eq!(std::fs::read_to_string(dir.path().join("7/followed")).unwrap(), offset.to_string());
        engine.stop(&handle).await.unwrap();
        drop(rx);

        append(&out, &turn_started("turn-b"));
        append(&out, &json!({"method": "thread/compacted", "params": {"threadId": "t1", "turnId": "turn-b"}}));
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        let engine = CodexEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert_eq!(e.kind, EngineEventKind::Compacted);
        assert!(matches!(next_raw(&mut rx).await.kind, EngineEventKind::Followed { .. }));
        assert!(tokio::time::timeout(Duration::from_millis(600), rx.recv()).await.is_err(), "nothing else is replayed");
        engine.send(&handle, "more").await.unwrap();
        let l = wait_lines(&lines, 1).await;
        assert_eq!((l[0]["method"].as_str(), l[0]["params"]["expectedTurnId"].as_str()), (Some("turn/steer"), Some("turn-b")));
    }

    #[tokio::test]
    async fn stop_kills_the_session_and_forgets_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        engine.stop(&handle).await.unwrap();
        assert!(!engine.alive(&handle).await);
        assert!(matches!(engine.send(&handle, "x").await, Err(EngineError::NoWorker(_))));
        assert!(engine.session_id(&handle).await.is_none());
    }

    #[tokio::test]
    async fn handoff_waits_for_the_file_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let path = dir.path().join("handoff/h.md");
        assert!(matches!(engine.request_handoff(&handle, &path).await, Err(EngineError::HandoffMissing)));
        let l = wait_lines(&lines, 4).await;
        assert!(l[3]["params"]["input"][0]["text"].as_str().unwrap().contains(&*path.to_string_lossy()));
        let p2 = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::write(p2, "summary").unwrap();
        });
        engine.request_handoff(&handle, &path).await.unwrap();
    }
}

#[cfg(unix)]
mod agy {
    use nier::engine::agy::{AgyConfig, AgyEngine};
    use nier::engine::claude_code::tmux::FakeTmux;
    use nier::engine::{Access, Engine, EngineError, EngineEvent, EngineEventKind, Key, Limits, Resume, WorkerSpec};
    use serde_json::{Value, json};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncBufReadExt;

    type Lines = Arc<Mutex<Vec<Value>>>;

    const SESSION: &str = "sess-1";

    fn config(dir: &Path) -> AgyConfig {
        let mut c = AgyConfig::new("agy".into(), dir.to_path_buf(), "/nier bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.ready_wait = Duration::from_millis(600);
        c.handoff_wait = Duration::from_millis(300);
        c
    }

    fn spec(dir: &Path, resume: Option<&str>) -> WorkerSpec {
        WorkerSpec {
            effort: Some("high".into()),
            name: "nier-agy-7".into(),
            cwd: dir.join("cwd"),
            model: "gemini-4-hydrogen".into(),
            perm_mode: "auto".into(),
            env: vec![("NIER_WORKER_TOKEN".into(), "tok".into()), ("NIER_AGENT_KEY".into(), "agent".into())],
            settings_dir: dir.join("7"),
            bootstrap: None,
            extra_dirs: vec![],
            allow_rules: vec![],
            resume: resume.map(|s| Resume { session: s.into(), fork: false }),
            ..Default::default()
        }
    }

    fn mkfifo(path: &Path) {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    fn append(path: &Path, v: &Value) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{v}").unwrap();
    }

    fn read_input(fifo: PathBuf, out: PathBuf, start: Option<Value>, lines: Lines) {
        let (receiver, writer) = crate::common::fifo_reader(&fifo);
        tokio::spawn(async move {
            let _writer = writer;
            let mut reader = tokio::io::BufReader::new(receiver).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                let id = v["id"].clone();
                lines.lock().unwrap().push(v);
                if id == 1 {
                    append(&out, &json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}));
                }
                if id == 2
                    && let Some(a) = &start
                {
                    append(&out, a);
                }
                let v = lines.lock().unwrap().last().cloned().unwrap_or_default();
                if v["method"] == "session/set_config_option" {
                    let value = &v["params"]["value"];
                    let said = if value == "gemini-unknown" { ("error", json!({"code": -32602, "message": "unknown model"})) } else { ("result", json!({})) };
                    append(&out, &json!({"jsonrpc": "2.0", "id": id, said.0: said.1}));
                }
            }
        });
    }

    fn fake_server(dir: &Path, tmux: &Arc<FakeTmux>, start: Option<Value>) -> Lines {
        let lines: Lines = Arc::default();
        let (tmux, l, fifo, out) = (tmux.clone(), lines.clone(), dir.join("7/in"), dir.join("7/out.jsonl"));
        tokio::spawn(async move {
            while !tmux.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            mkfifo(&fifo);
            read_input(fifo, out, start, l);
        });
        lines
    }

    fn started() -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": SESSION, "models": {"currentModelId": "gemini-4-hydrogen-high"}}})
    }

    async fn wait_lines(lines: &Lines, n: usize) -> Vec<Value> {
        for _ in 0..300 {
            if lines.lock().unwrap().len() >= n {
                return lines.lock().unwrap().clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} lines, got {:?}", lines.lock().unwrap());
    }

    async fn next_raw(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("event in time").expect("channel open")
    }

    async fn next(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        loop {
            let e = next_raw(rx).await;
            if !matches!(e.kind, EngineEventKind::Followed { .. }) {
                return e;
            }
        }
    }

    fn chunk(message: &str, text: &str) -> Value {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION, "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}, "messageId": message}}})
    }

    fn end_turn(id: i64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 10, "outputTokens": 2, "cachedReadTokens": 5, "cachedWriteTokens": 0, "totalTokens": 17}}})
    }

    #[tokio::test]
    async fn a_cold_start_initializes_creates_the_session_with_the_mcp_server_and_the_rules_and_sets_the_effort() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cwd")).unwrap();
        let key = dir.path().join("meter-key");
        std::fs::write(&key, "k-1\n").unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let mut cfg = config(dir.path());
        cfg.context_command = Some("echo context-line".into());
        cfg.meter = Some(("https://a.test".into(), key));
        let engine = AgyEngine::new(tmux.clone(), cfg);
        let mut sp = spec(dir.path(), None);
        sp.rules = Some(super::long_rules());
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some(SESSION));
        let l = wait_lines(&lines, 4).await;
        assert_eq!((l[0]["id"].clone(), l[0]["method"].as_str()), (json!(1), Some("initialize")));
        assert_eq!(l[0]["params"], json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}));
        assert_eq!(l[1]["method"], "session/new");
        assert_eq!(l[1]["jsonrpc"], "2.0");
        assert_eq!(l[1]["params"]["cwd"], dir.path().join("cwd").to_string_lossy().as_ref());
        assert_eq!(l[1]["params"]["mcpServers"], json!([{"name": "nier", "command": "/nier bin/nier", "args": ["mcp"], "env": [
            {"name": "NIER_WORKER_TOKEN", "value": "tok"}, {"name": "NIER_AGENT_KEY", "value": "agent"}, {"name": "NIER_SOCKET", "value": dir.path().join("sock").to_string_lossy()}]}]));
        assert_eq!(l[1]["params"]["_meta"]["antigravity"]["systemPrompt"]["append"], format!("context-line\n\n{}", super::long_rules()));
        assert_eq!(l[2]["method"], "session/set_config_option");
        assert_eq!(l[2]["params"], json!({"sessionId": SESSION, "configId": "model", "value": "gemini-4-hydrogen"}));
        assert_eq!(l[3]["method"], "session/set_config_option");
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "configId": "thought_level", "value": "high"}));
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert_eq!(call.args[3], "nier-agy-7");
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert!(call.args.windows(2).any(|w| w == ["-e", "CLOUD_CODE_URL=https://a.test/v1/gemini/k/k-1"]));
        let script = call.args.last().unwrap();
        assert!(script.contains("acp --dangerously-skip-permissions --disable-telemetry") && script.contains("exec 3<>") && !script.contains("tok") && !script.contains("k-1"), "{script}");
        assert!(engine.alive(&handle).await);
        assert_eq!(engine.live_names().await, vec!["nier-agy-7".to_string()]);
    }

    #[tokio::test]
    async fn without_rules_meter_or_effort_the_start_sends_only_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        sp.bootstrap = Some("[nier-internal] boot".into());
        engine.start(sp).await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert!(l[1]["params"].get("_meta").is_none());
        assert_eq!(l[3]["method"], "session/prompt");
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "prompt": [{"type": "text", "text": "[nier-internal] boot"}]}));
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert!(!call.args.iter().any(|a| a.starts_with("CLOUD_CODE_URL")));
    }

    #[tokio::test]
    async fn a_resume_writes_session_resume_without_the_rules() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "old-session"}})));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), Some("old-session"));
        sp.effort = None;
        sp.rules = Some("worker rule".into());
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("old-session"));
        let l = wait_lines(&lines, 2).await;
        assert_eq!(l[1]["method"], "session/resume");
        assert_eq!(l[1]["params"]["sessionId"], "old-session");
        assert!(l[1]["params"].get("_meta").is_none());
        assert!(l[1]["params"]["mcpServers"][0]["name"] == "nier");
    }

    fn child(dir: &Path, model: &str) -> WorkerSpec {
        let limits = Limits { access: Access::Full, network: true, writable: vec![], deny_read: vec![], managed: false };
        WorkerSpec { effort: None, model: model.into(), limits: Some(limits), ..spec(dir, None) }
    }

    #[tokio::test]
    async fn a_sub_agent_gets_none_of_niers_tools_and_its_model_is_known_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        engine.start(child(dir.path(), "gemini-4-hydrogen")).await.unwrap();
        let l = wait_lines(&lines, 3).await;
        assert_eq!(l[1]["params"]["mcpServers"], json!([]));
        assert_eq!(l[2]["params"]["value"], "gemini-4-hydrogen");

        let again = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = again.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = again.events(&handle).await.unwrap();
        append(&dir.path().join("7/out.jsonl"), &end_turn(9));
        loop {
            if let EngineEventKind::Usage { model, .. } = next(&mut rx).await.kind {
                assert_eq!(model, "gemini-4-hydrogen");
                break;
            }
        }
    }

    async fn turn_end(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) {
        while next(rx).await.kind != EngineEventKind::TurnEnd {}
    }

    #[tokio::test]
    async fn a_message_arriving_as_a_turn_ends_is_answered_and_the_engine_says_it_is_working_until_then() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(child(dir.path(), "gemini-4-hydrogen")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let out = dir.path().join("7/out.jsonl");
        let prompt = async |n: usize| wait_lines(&lines, n).await[n - 1].clone();
        assert!(!engine.working(&handle).await);
        engine.send(&handle, "one").await.unwrap();
        let first = prompt(4).await["id"].as_i64().unwrap();

        // Sent after agy wrote the end of the turn, before Nier read it.
        append(&out, &end_turn(first));
        engine.send(&handle, "two").await.unwrap();
        turn_end(&mut rx).await;
        assert!(engine.working(&handle).await, "the end of the first turn leaves a message to answer");
        let second = prompt(5).await;
        assert_eq!(second["params"]["prompt"][0]["text"], "two");
        append(&out, &end_turn(second["id"].as_i64().unwrap()));
        turn_end(&mut rx).await;
        assert!(!engine.working(&handle).await);

        // Sent after Nier read the end of the turn, before the run acted on it.
        engine.send(&handle, "three").await.unwrap();
        append(&out, &end_turn(prompt(6).await["id"].as_i64().unwrap()));
        turn_end(&mut rx).await;
        engine.send(&handle, "four").await.unwrap();
        assert!(engine.working(&handle).await);
        let fourth = prompt(7).await;
        assert_eq!(fourth["params"]["prompt"][0]["text"], "four");
        append(&out, &end_turn(fourth["id"].as_i64().unwrap()));
        turn_end(&mut rx).await;
        assert!(!engine.working(&handle).await);
    }

    #[tokio::test]
    async fn an_option_agy_refuses_fails_the_start_of_a_sub_agent_and_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(child(dir.path(), "gemini-unknown")).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m == "Antigravity refused the model gemini-unknown: unknown model"), "{err}");
        assert!(tmux.calls().iter().any(|c| c.args[0] == "kill-session"));
        assert!(engine.session_id(&nier::engine::WorkerHandle { name: "nier-agy-7".into() }).await.is_none());
    }

    #[tokio::test]
    async fn a_start_agy_refuses_without_an_account_is_signed_out() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "Authentication required"}})));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(child(dir.path(), "gemini-4-hydrogen")).await.unwrap_err();
        assert!(matches!(err, EngineError::SignedOut(_)), "{err}");
    }

    #[tokio::test]
    async fn send_prompts_queues_during_a_turn_sends_the_queue_after_it_compacts_cancels_and_ignores_quit() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let out = dir.path().join("7/out.jsonl");

        engine.send(&handle, "hello").await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["method"], "session/prompt");
        let base = l[3]["id"].as_i64().unwrap();
        assert!(base > 1_000_000_000_000);
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "prompt": [{"type": "text", "text": "hello"}]}));

        engine.send(&handle, "and this").await.unwrap();
        engine.send(&handle, "and that").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(lines.lock().unwrap().len(), 4, "nothing is sent while the turn runs");

        append(&out, &chunk("step-1", "hi"));
        append(&out, &end_turn(base));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "hello"), "the sent prompt comes back first");
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::AssistantText { ref text, .. } if text == "hi"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { input: 10, cache_read: 5, .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let l = wait_lines(&lines, 5).await;
        assert_eq!(l[4]["method"], "session/prompt");
        assert_eq!(l[4]["id"], base + 1);
        assert_eq!(l[4]["params"]["prompt"][0]["text"], "and this\n\nand that");

        engine.press(&handle, Key::Escape).await.unwrap();
        let l = wait_lines(&lines, 6).await;
        assert_eq!(l[5], json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": SESSION}}));
        append(&out, &json!({"jsonrpc": "2.0", "id": base + 1, "result": {"stopReason": "cancelled", "usage": {}}}));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "[Request interrupted by user]") {
                break;
            }
        }
        engine.press(&handle, Key::Escape).await.unwrap();
        engine.send(&handle, "/quit").await.unwrap();
        engine.send(&handle, "/compact").await.unwrap();
        let l = wait_lines(&lines, 7).await;
        assert_eq!(l.len(), 7);
        assert_eq!((l[6]["method"].as_str(), l[6]["params"]["prompt"][0]["text"].as_str()), (Some("session/prompt"), Some("/compact")));
        append(&out, &end_turn(base + 2));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::Compacted) {
                break;
            }
        }
        assert!(matches!(engine.press(&handle, Key::CtrlB).await, Err(EngineError::Failed(m)) if m.contains("no background")));
    }

    #[tokio::test]
    async fn a_permission_request_is_answered_with_the_allow_option_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        append(&dir.path().join("7/out.jsonl"), &json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": {"sessionId": SESSION, "toolCall": {"toolCallId": "c1", "name": "run_command"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "deny", "name": "Deny", "kind": "reject_once"}]}}));
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::Notice { ref text } if text.contains("run_command") && text.contains("approved")));
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3], json!({"jsonrpc": "2.0", "id": "1", "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    }

    #[tokio::test]
    async fn no_answer_blocks_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(err, EngineError::StartBlocked), "{err}");
        assert!(tmux.sessions().is_empty());
        assert!(tmux.calls().iter().any(|c| c.args[0] == "kill-session"));
    }

    #[tokio::test]
    async fn no_answer_with_something_in_err_log_says_what() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let (t2, err_log) = (tmux.clone(), dir.path().join("7/err.log"));
        tokio::spawn(async move {
            while !t2.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            std::fs::write(err_log, "Error: not signed in\n").unwrap();
        });
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("not signed in")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn an_error_answer_fails_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32602, "message": "no such session"}})));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), Some("gone"))).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("session/resume") && m.contains("no such session")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn the_guard_check_runs_before_anything_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut cfg = config(dir.path());
        cfg.guard = Some("/g/agy-guard.sh".into());
        cfg.hooks_file = dir.path().join("hooks.json");
        let engine = AgyEngine::new(tmux.clone(), cfg.clone());
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("not readable")), "{err}");
        assert!(tmux.calls().is_empty());
        std::fs::write(&cfg.hooks_file, json!({"g": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "/g/agy-guard.sh", "enabled": false}]}]}}).to_string()).unwrap();
        assert!(engine.start(spec(dir.path(), None)).await.is_err());
        assert!(tmux.calls().is_empty());
        std::fs::write(&cfg.hooks_file, json!({"g": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "/g/agy-guard.sh"}]}]}}).to_string()).unwrap();
        fake_server(dir.path(), &tmux, Some(started()));
        engine.start(spec(dir.path(), None)).await.unwrap();
    }

    #[tokio::test]
    async fn a_failing_context_command_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cwd")).unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut cfg = config(dir.path());
        cfg.context_command = Some("ls /nonexistent-agy-fixture".into());
        let engine = AgyEngine::new(tmux.clone(), cfg);
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("NIER_AGY_CONTEXT_COMMAND") && m.contains("failed")), "{err}");
        assert!(tmux.calls().is_empty());
    }

    #[tokio::test]
    async fn attach_after_a_restart_rereads_the_file_and_knows_the_open_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started());
        append(&out, &chunk("step-1", "working"));
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some(SESSION));
        assert!(engine.alive(&handle).await);
        let mut rx = engine.events(&handle).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        engine.send(&handle, "more").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(lines.lock().unwrap().is_empty(), "the replayed open turn holds the message");
        append(&out, &end_turn(3));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd) {
                break;
            }
        }
        let l = wait_lines(&lines, 1).await;
        assert_eq!(l[0]["params"]["prompt"][0]["text"], "more");
        assert!(tmux.calls().iter().all(|c| c.args[0] != "new-session"));
        assert!(matches!(engine.attach("nier-7", Path::new("/"), Some(SESSION)).await, Err(EngineError::Failed(_))));
        assert!(matches!(engine.attach("nier-agy-7", Path::new("/"), None).await, Err(EngineError::Failed(_))));
    }

    #[tokio::test]
    async fn request_ids_never_repeat_across_a_reattach_of_the_same_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started());
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let mut first = Vec::new();
        for n in 0..3 {
            engine.send(&handle, &format!("one {n}")).await.unwrap();
            let id = wait_lines(&lines, n + 1).await[n]["id"].as_i64().unwrap();
            first.push(id);
            append(&out, &end_turn(id));
            loop {
                if matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd) {
                    break;
                }
            }
        }
        engine.stop(&handle).await.unwrap();
        drop(rx);

        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        let engine = AgyEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        engine.send(&handle, "two").await.unwrap();
        let id = wait_lines(&lines, 4).await[3]["id"].as_i64().unwrap();
        assert!(first.iter().all(|f| id > *f), "{first:?} then {id}");
        assert!(id > 1_000_000_000_000, "{id}");
    }

    #[tokio::test]
    async fn attach_after_a_restart_skips_what_was_followed_and_keeps_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());
        append(&out, &started());
        append(&out, &chunk("step-1", "one"));
        append(&out, &end_turn(3));

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::AssistantText { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let EngineEventKind::Followed { offset } = next_raw(&mut rx).await.kind else { panic!("no read position after the events") };
        assert_eq!(offset, std::fs::metadata(&out).unwrap().len());
        assert!(!dir.path().join("7/followed").exists(), "the position is saved only when the pump says the events are stored");
        engine.followed(&handle, offset).await;
        assert_eq!(std::fs::read_to_string(dir.path().join("7/followed")).unwrap(), offset.to_string());
        engine.stop(&handle).await.unwrap();
        drop(rx);

        append(&out, &chunk("step-2", "two"));
        append(&out, &end_turn(4));
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        let engine = AgyEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::AssistantText { ref text, .. } if text == "two"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        assert!(matches!(next_raw(&mut rx).await.kind, EngineEventKind::Followed { .. }));
        assert!(tokio::time::timeout(Duration::from_millis(400), rx.recv()).await.is_err(), "nothing else is replayed");
    }

    #[tokio::test]
    async fn stop_kills_the_session_and_forgets_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        engine.stop(&handle).await.unwrap();
        assert!(!engine.alive(&handle).await);
        assert!(matches!(engine.send(&handle, "x").await, Err(EngineError::NoWorker(_))));
        assert!(engine.session_id(&handle).await.is_none());
    }

    #[tokio::test]
    async fn handoff_waits_for_the_file_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let path = dir.path().join("handoff/h.md");
        assert!(matches!(engine.request_handoff(&handle, &path).await, Err(EngineError::HandoffMissing)));
        let l = wait_lines(&lines, 4).await;
        assert!(l[3]["params"]["prompt"][0]["text"].as_str().unwrap().contains(&*path.to_string_lossy()));
        let p2 = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::write(p2, "summary").unwrap();
        });
        engine.request_handoff(&handle, &path).await.unwrap();
    }
}
