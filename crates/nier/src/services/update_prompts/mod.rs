pub mod file;
pub mod question;

use crate::AppState;
use crate::db::items::{self as iq, By};
use crate::db::now_ms;
use crate::db::update_prompts::{self as q, PromptRow};
use crate::error::ServiceResult;
use crate::services::items;
use file::PromptFile;
use std::collections::HashSet;

/// Records each prompt met for the first time (offered if it finds work, else unneeded for good); the first that concerns this computer makes nier-update.
pub async fn at_start(state: &AppState, files: &[PromptFile]) -> ServiceResult<()> {
    let rows = q::all(&state.pool).await?;
    let replaced: HashSet<&str> = files.iter().flat_map(|f| f.front.replaces.iter().map(String::as_str)).collect();
    for file in files {
        let id = file.front.id.as_str();
        if replaced.contains(id) || rows.iter().any(|r| r.id == id) {
            continue;
        }
        let seen = now_ms();
        let found = match question::rows(state, &file.front.when, seen).await {
            Ok(found) => found.len() as i64,
            Err(e) => {
                tracing::warn!(prompt = id, error = %e, "update prompt not examined");
                continue;
            }
        };
        for old in rows.iter().filter(|r| file.front.replaces.contains(&r.id) && matches!(r.state.as_str(), "offered" | "later")) {
            replace(state, old, &file.front.title).await?;
        }
        let new_state = if found == 0 { "unneeded" } else { "offered" };
        q::insert(&state.pool, id, &file.front.title, new_state, seen, found).await?;
    }
    if q::all(&state.pool).await?.iter().any(|r| r.state != "unneeded") {
        crate::services::topics::ensure_update(state).await?;
    }
    Ok(())
}

async fn replace(state: &AppState, old: &PromptRow, by: &str) -> ServiceResult<()> {
    if let Some(item_id) = old.item_id {
        iq::close(&state.pool, item_id, &format!("replaced by {by}"), false, By::Nier, now_ms()).await?;
        if let Some(item) = iq::get(&state.pool, item_id).await? {
            items::publish(state, item).await?;
        }
    }
    q::set_state(&state.pool, &old.id, "replaced").await?;
    Ok(())
}
