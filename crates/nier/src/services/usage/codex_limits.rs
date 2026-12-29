//! Codex's own limits: what a conversation was last told. No process is started to read them.

use crate::AppState;
use crate::db::limits;
use crate::engine::EngineKind;
use crate::services::usage::sign_in::SignInReader;
use crate::services::usage::{AccountState, AccountUsage, LimitWindow};
use crate::util::sync::lock;
use async_trait::async_trait;

const ENGINE: &str = EngineKind::Codex.id();

pub struct CodexReader;

#[async_trait]
impl SignInReader for CodexReader {
    fn key(&self) -> &'static str {
        ENGINE
    }

    async fn read(&self, state: &AppState, _: i64) -> Option<AccountUsage> {
        let account = |state: AccountState, windows: Vec<LimitWindow>, read_at: Option<i64>| AccountUsage { name: None, state, windows, read_at };
        let plan = lock(&state.accounts.codex_plan).clone();
        if plan.as_deref() == Some("apiKey") {
            return Some(account(AccountState::ApiKey, Vec::new(), None));
        }
        let rows = match limits::read(&state.pool, ENGINE).await {
            Ok(rows) => rows,
            Err(e) => return Some(account(AccountState::Failed { message: e.to_string() }, Vec::new(), None)),
        };
        if rows.is_empty() {
            return plan.map(|_| account(AccountState::NotGiven, Vec::new(), None));
        }
        let read_at = rows.iter().map(|r| r.read_at).max();
        let windows = rows.into_iter().map(|r| LimitWindow { key: r.window_key, used_pct: r.used_pct, resets_at: r.resets_at }).collect();
        Some(account(AccountState::Read, windows, read_at))
    }
}
