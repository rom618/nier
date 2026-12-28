use crate::engine::EngineEventKind;
use crate::util::sync::lock;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// `272K` or `1M`; `1.0M` is a rounded figure too far from the real one to count with.
fn count(shown: &str) -> Option<i64> {
    if let Some(m) = shown.strip_suffix('M') {
        return m.parse::<i64>().ok().map(|m| m * 1_000_000);
    }
    match shown.strip_suffix('K') {
        Some(k) => k.parse::<f64>().ok().map(|k| (k * 1_000.0).round() as i64),
        None => shown.parse().ok(),
    }
}

/// The window of `provider/model` in the table of `pi --list-models`.
fn window(table: &str, key: &str) -> Option<i64> {
    let (provider, model) = key.split_once('/')?;
    table.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|c| c.len() > 2 && c[0] == provider && c[1] == model).and_then(|c| count(c[2])).filter(|w| *w > 0)
}

async fn read_window(pi_bin: &str, cwd: &Path, key: &str) -> Result<i64, String> {
    let run = tokio::process::Command::new(pi_bin).arg("--list-models").current_dir(cwd).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(COMMAND_TIMEOUT, run).await.map_err(|_| format!("no answer in {} s", COMMAND_TIMEOUT.as_secs()))?.map_err(|e| e.to_string())?;
    window(&String::from_utf8_lossy(&out.stdout), key).ok_or_else(|| format!("`--list-models` gives no exact window for {key}"))
}

/// The footer of pi: the tokens of the last answer over the full window, one decimal, `?` after a summary (dist/core/agent-session.js, getContextUsage).
fn footer_percent(tokens: i64, window: i64) -> Option<f64> {
    (tokens > 0).then(|| (tokens as f64 * 1_000.0 / window as f64).round() / 10.0)
}

/// Follows what the footer of pi shows, for the model of the last answer.
pub struct Gauge {
    pi_bin: String,
    cwd: std::path::PathBuf,
    model: Arc<Mutex<Option<String>>>,
    read: Arc<Mutex<Option<(String, i64)>>>,
    asked: Option<String>,
    used: i64,
    window: Option<i64>,
    percent: Option<f64>,
}

impl Gauge {
    pub fn new(pi_bin: String, cwd: std::path::PathBuf, model: Arc<Mutex<Option<String>>>) -> Self {
        Self { pi_bin, cwd, model, read: Arc::default(), asked: None, used: 0, window: None, percent: None }
    }

    pub fn note(&mut self, kind: &EngineEventKind) {
        if let EngineEventKind::ContextUsed { tokens } = kind {
            self.used = *tokens;
        }
    }

    fn ask(&self, key: String) {
        let (bin, cwd, model, read) = (self.pi_bin.clone(), self.cwd.clone(), self.model.clone(), self.read.clone());
        tokio::spawn(async move {
            match read_window(&bin, &cwd, &key).await {
                Ok(window) if lock(&model).as_deref() == Some(key.as_str()) => *lock(&read) = Some((key, window)),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "the window of pi is not known, no context percentage"),
            }
        });
    }

    pub fn changes(&mut self) -> Vec<EngineEventKind> {
        let model = lock(&self.model).clone();
        if model != self.asked {
            self.asked = model.clone();
            if let Some(key) = model {
                self.ask(key);
            }
        }
        let window = lock(&self.read).as_ref().filter(|(key, _)| Some(key) == self.asked.as_ref()).map(|(_, w)| *w);
        let percent = window.and_then(|w| footer_percent(self.used, w));
        let mut out = Vec::new();
        if let Some(tokens) = window.filter(|_| window != self.window) {
            self.window = window;
            out.push(EngineEventKind::ContextWindow { tokens });
        }
        if percent != self.percent {
            self.percent = percent;
            out.push(EngineEventKind::ContextPercent { percent });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "provider        model                         context  max-out  thinking  images
ccflare-codex   astra                         272K     128K     yes       yes
ccflare-openai  openai/Qwen4-35B-A3B-2.65bpw  204.8K   16.4K    no        no
google          gemini                        1.0M     65.5K    yes       yes
anthropic       opus                          1M       64K      yes       yes
";

    #[test]
    fn the_window_is_read_from_the_model_table_unless_it_is_rounded_too_far() {
        assert_eq!(window(TABLE, "ccflare-codex/astra"), Some(272_000));
        assert_eq!(window(TABLE, "ccflare-openai/openai/Qwen4-35B-A3B-2.65bpw"), Some(204_800));
        assert_eq!(window(TABLE, "anthropic/opus"), Some(1_000_000));
        assert_eq!(window(TABLE, "google/gemini"), None);
        assert_eq!(window(TABLE, "ccflare-codex/other"), None);
    }

    #[test]
    fn the_footer_counts_against_the_full_window_with_one_decimal() {
        assert_eq!(footer_percent(255_616, 272_000), Some(94.0));
        assert_eq!(footer_percent(12_345, 272_000), Some(4.5));
        assert_eq!(footer_percent(0, 272_000), None);
    }
}
