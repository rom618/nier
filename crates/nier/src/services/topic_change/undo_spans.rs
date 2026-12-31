//! Undo of the changes whose record is not a topic as it was before.

use super::UndoOut;
use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::now_ms;
use crate::error::ServiceResult;
use crate::services::stream::StreamMsg;
use crate::util::said::Said;

pub(super) async fn undo_spans(state: &AppState, row: &AppliedRow, applied_id: i64, dry_run: bool) -> ServiceResult<UndoOut> {
    let mut changes = Vec::new();
    match row.action.as_str() {
        "split" => crate::services::split::undo(state, row, dry_run, &mut changes).await?,
        "attach_session" | "cull_session" => crate::services::transcript_change::undo(state, row, dry_run, &mut changes).await?,
        crate::services::info_change::ACTION => crate::services::info_change::undo(state, row, dry_run, &mut changes).await?,
        _ => crate::services::move_events::undo(state, row, dry_run, &mut changes).await?,
    }
    if !dry_run {
        aq::mark_undone(&state.pool, applied_id, now_ms()).await?;
        state.bus.send(StreamMsg::Topics);
    }
    let hint = dry_run.then(|| "nothing changed yet; send dry_run false to undo".to_string());
    Ok(UndoOut { applied_id, dry_run, undone: !dry_run, changes: changes.iter().map(Said::to_string).collect(), changes_said: changes, hint })
}
