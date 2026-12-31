#![cfg(unix)]
mod common;

use nier::engine::agy::AgyConfig;
use nier::engine::agy::app::server_script;
use nier::engine::claude_code::adapter::keystrokes;
use nier::engine::claude_code::tmux::{self, RealTmux, TmuxRunner};
use std::io::Write;
use std::path::PathBuf;

const NAME: &str = "nier-semicolon-live";
const TEXT: &str = "was loaded);\nthe agent route;\nthe messages on the left;\nend \\;\nx;;";

#[tokio::test]
#[ignore = "needs tmux; run with TMUX_TMPDIR=<private folder> and --ignored"]
async fn typed_lines_keep_their_trailing_semicolons() {
    let tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
    assert!(tmp != PathBuf::from("/tmp"), "TMUX_TMPDIR must not be /tmp");
    let t = RealTmux;
    assert!(t.run(tmux::new_session(NAME, "/", &[], &["sh".into(), "-c".into(), "stty -echo; exec cat".into()]), None).await.unwrap().success);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for call in keystrokes(NAME, TEXT) {
        assert!(t.run(call, None).await.unwrap().success);
    }
    assert!(t.run(tmux::press(NAME, "Enter"), None).await.unwrap().success);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let pane = t.run(tmux::capture(NAME), None).await.unwrap().stdout;
    t.run(tmux::kill_session(NAME), None).await.unwrap();
    let lines: Vec<&str> = pane.lines().take(5).collect();
    assert_eq!(lines, ["was loaded);", "the agent route;", "the messages on the left;", "end \\;", "x;;"]);
}

async fn file_says(path: &std::path::Path, text: &str) {
    for _ in 0..500 {
        if std::fs::read_to_string(path).is_ok_and(|s| s.contains(text)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{} never said {text}", path.display());
}

#[tokio::test]
#[ignore = "needs tmux; run with TMUX_TMPDIR=<private folder> and --ignored"]
async fn an_agy_that_ignores_the_hang_up_reads_what_nier_writes_and_ends_with_its_session() {
    let tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
    assert!(tmp != PathBuf::from("/tmp"), "TMUX_TMPDIR must not be /tmp");
    let dir = tempfile::tempdir().unwrap();
    let (got, ended) = (dir.path().join("got"), dir.path().join("ended"));
    let body = format!("trap '' HUP\ncat >{}\necho ended >{}", got.display(), ended.display());
    let agy = common::fake_program(dir.path(), "agy", &body).display().to_string();
    let cfg = AgyConfig::new(agy, dir.path().into(), "nier".into(), dir.path().join("sock"));
    let script = server_script(&cfg, dir.path());
    let t = RealTmux;
    assert!(t.run(tmux::new_session("nier-agy-hangup", "/", &[], &["sh".into(), "-c".into(), script]), None).await.unwrap().success);
    for _ in 0..500 {
        if got.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    std::fs::OpenOptions::new().write(true).open(dir.path().join("in")).unwrap().write_all(b"hello\n").unwrap();
    file_says(&got, "hello").await;
    assert!(!ended.exists());
    t.run(tmux::kill_session("nier-agy-hangup"), None).await.unwrap();
    file_says(&ended, "ended").await;
}
