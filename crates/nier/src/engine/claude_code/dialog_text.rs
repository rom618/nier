use super::ask;
use super::tmux::{self, TmuxRunner};
use crate::engine::{DialogMiss, EngineError, EngineResult};

const HISTORY_LINES: u32 = 1000;

pub(super) async fn read(runner: &dyn TmuxRunner, name: &str) -> EngineResult<Result<String, DialogMiss>> {
    let out = runner.run(tmux::capture_history(name, HISTORY_LINES), None).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))?;
    if !out.success {
        return Err(EngineError::Failed("tmux: capture-pane failed".into()));
    }
    Ok(match ask::dialog_miss(&out.stdout) {
        None => Ok(ask::text_above_dialog(&out.stdout).unwrap_or_default()),
        Some(miss) => Err(miss),
    })
}
