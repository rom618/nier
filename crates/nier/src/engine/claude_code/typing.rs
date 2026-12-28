use super::adapter::{ClaudeCodeEngine, keystrokes, no_line_continuation, typed};
use super::landing::{Landed, covered, landed};
use super::tmux;
use crate::engine::{EngineError, EngineResult};
use std::time::Duration;

const TYPE_TRIES: usize = 3;
const BOX_POLL: Duration = Duration::from_millis(50);

/// Ctrl+U takes one shown row, then its line break; a press on an empty box does nothing.
fn clear_presses(text: &str) -> u16 {
    (2 * (text.lines().count() + text.chars().count() / 100 + 1)).min(2000) as u16
}

impl ClaudeCodeEngine {
    pub(super) async fn enter_text(&self, name: &str, text: &str) -> EngineResult<()> {
        self.type_text(name, &tmux::without_keys(text)).await?;
        tokio::time::sleep(self.cfg.paste_delay).await;
        self.uncovered(name).await?;
        self.tmux(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    /// Enter goes only once the box shows the whole text: a dialog that closes meanwhile drops its first lines, and an Enter read late in the same burst is taken as text.
    pub(super) async fn enter_checked(&self, name: &str, text: &str) -> EngineResult<()> {
        let text = &*tmux::without_keys(text);
        let before = self.watch_box(name, text, |l| *l != Landed::Unseen).await?;
        let mut landed = before.clone();
        for attempt in 0..TYPE_TRIES {
            if landed == Landed::Whole {
                break;
            }
            if attempt > 0 {
                tracing::info!(target: "applog", component = "conversation", worker = name, chars = text.chars().count(), "message cut while typing, typed again");
                self.uncovered(name).await?;
                self.tmux(tmux::press_times(name, "C-u", clear_presses(text)), None).await?;
                if self.watch_box(name, text, |l| *l == Landed::Empty).await? != Landed::Empty {
                    return Err(EngineError::Failed("the input box kept a part of the message".into()));
                }
            }
            self.type_text(name, text).await?;
            tokio::time::sleep(self.cfg.paste_delay).await;
            landed = self.settled_box(name, text).await?;
            if landed == Landed::Unseen || (before != Landed::Empty && landed != Landed::Empty) {
                break;
            }
        }
        // An Enter with text in the box is harmless on a dialog that opens at that instant; on an empty box it approves the command.
        if landed == Landed::Empty {
            return Err(EngineError::Failed("the input box stayed empty".into()));
        }
        self.tmux(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    async fn pane(&self, name: &str) -> EngineResult<String> {
        let out = self.tmux(tmux::capture(name), None).await?;
        if out.success { Ok(out.stdout) } else { Err(EngineError::Failed("the agent's terminal is gone".into())) }
    }

    /// Waits as long as a dialog is on the pane: a key typed there may answer it.
    pub(super) async fn uncovered(&self, name: &str) -> EngineResult<()> {
        while covered(&self.pane(name).await?) {
            tokio::time::sleep(BOX_POLL).await;
        }
        Ok(())
    }

    pub(super) async fn refuse_covered(&self, name: &str) -> EngineResult<()> {
        if covered(&self.pane(name).await?) { Err(EngineError::Failed(crate::engine::DIALOG_OPEN.into())) } else { Ok(()) }
    }

    async fn watch_box(&self, name: &str, text: &str, until: impl Fn(&Landed) -> bool) -> EngineResult<Landed> {
        let mut started = std::time::Instant::now();
        loop {
            let now = landed(&self.pane(name).await?, text);
            if now == Landed::Covered {
                started = std::time::Instant::now();
            } else if until(&now) || started.elapsed() >= self.cfg.box_wait {
                return Ok(now);
            }
            tokio::time::sleep(BOX_POLL).await;
        }
    }

    /// The box once it holds the whole text, or once it has stopped changing without it, never while a dialog hides it. A frame with no box is a half-drawn screen unless it lasts.
    async fn settled_box(&self, name: &str, text: &str) -> EngineResult<Landed> {
        let mut started = std::time::Instant::now();
        let (mut last, mut since) = (Landed::Unseen, started);
        let mut unseen_since = None;
        loop {
            let now = landed(&self.pane(name).await?, text);
            if now == Landed::Covered {
                (last, started, unseen_since) = (Landed::Unseen, std::time::Instant::now(), None);
                tokio::time::sleep(BOX_POLL).await;
                continue;
            }
            if now == Landed::Unseen {
                if unseen_since.get_or_insert_with(std::time::Instant::now).elapsed() >= self.cfg.box_settle {
                    return Ok(now);
                }
            } else {
                unseen_since = None;
                if now != last {
                    (last, since) = (now, std::time::Instant::now());
                }
            }
            let still = last != Landed::Unseen && since.elapsed() >= self.cfg.box_settle;
            if last == Landed::Whole || still || started.elapsed() >= self.cfg.box_wait {
                return Ok(last);
            }
            tokio::time::sleep(BOX_POLL).await;
        }
    }

    async fn type_text(&self, name: &str, text: &str) -> EngineResult<()> {
        let text = no_line_continuation(text);
        if typed(&text) {
            for call in keystrokes(name, &text) {
                self.uncovered(name).await?;
                if !self.tmux(call, None).await?.success {
                    return Err(EngineError::Failed("tmux send-keys failed".into()));
                }
            }
            return Ok(());
        }
        let buffer = format!("{name}-in");
        let loaded = self.tmux(tmux::load_buffer(&buffer), Some(text.as_bytes().to_vec())).await?;
        if !loaded.success {
            return Err(EngineError::Failed("tmux load-buffer failed".into()));
        }
        self.uncovered(name).await?;
        let pasted = self.tmux(tmux::paste_buffer(&buffer, name), None).await?;
        if !pasted.success {
            return Err(EngineError::Failed("tmux paste-buffer failed".into()));
        }
        Ok(())
    }
}
