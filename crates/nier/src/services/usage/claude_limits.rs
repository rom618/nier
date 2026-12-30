//! Claude's own limits: what its status line hands Nier, and whether it is signed in. Nier reads no credential.

use crate::AppState;
use crate::db::{Pool, limits};
use crate::error::ServiceResult;
use crate::services::usage::sign_in::SignInReader;
use crate::services::usage::{AccountState, AccountUsage, LimitWindow};
use crate::util::sync::lock;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ENGINE: &str = "claude";
const WEEK: &str = "7d";
const AUTH_EVERY_MS: i64 = 600_000;
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const SIGN_IN: &str = "claude auth login";

/// The `rate_limits` object of the status line: used share and reset time of each window it has.
pub fn parse_claude_limits(limits: &Value) -> Vec<LimitWindow> {
    [("five_hour", "5h"), ("seven_day", WEEK)]
        .into_iter()
        .filter_map(|(field, key)| {
            let window = limits.get(field)?;
            let used = window.get("used_percentage")?.as_f64()?;
            let resets_at = window.get("resets_at").and_then(Value::as_i64).map(|secs| secs * 1000);
            Some(LimitWindow { key: key.into(), used_pct: (used * 10.0).round() / 10.0, resets_at })
        })
        .collect()
}

/// What `claude auth status` says: exit code 0 or 1, and `authMethod`.
fn parse_auth(code: Option<i32>, stdout: &str, stderr: &str) -> AccountState {
    match code {
        Some(1) => AccountState::SignedOut { how: SIGN_IN.into() },
        Some(0) => match serde_json::from_str::<Value>(stdout).unwrap_or_default()["authMethod"].as_str() {
            Some("api_key" | "api_key_helper") => AccountState::ApiKey,
            Some("third_party") => AccountState::NotGiven,
            _ => AccountState::Waiting,
        },
        _ => {
            let said = stderr.lines().find(|l| !l.trim().is_empty()).map(str::to_string);
            AccountState::Failed { message: said.unwrap_or_else(|| "`claude auth status` did not finish".into()) }
        }
    }
}

/// Keeps what a status line says, dated by the model call it came with; `answered` means the API has answered in that session.
pub async fn record(state: &AppState, rate_limits: Option<&Value>, answered: bool, read_at: i64) -> ServiceResult<()> {
    let windows = rate_limits.map(parse_claude_limits).unwrap_or_default();
    if !windows.is_empty() {
        state.accounts.status_without_limits.store(false, Ordering::Relaxed);
    } else if answered {
        state.accounts.status_without_limits.store(true, Ordering::Relaxed);
    }
    for w in windows {
        limits::save(&state.pool, ENGINE, &w.key, w.used_pct, w.resets_at, read_at).await?;
        if let (WEEK, Some(end)) = (w.key.as_str(), w.resets_at) {
            limits::step(&state.pool, ENGINE, end, w.used_pct, read_at).await?;
        }
    }
    Ok(())
}

/// The end of the week Claude last gave, while it is still running.
pub async fn week_reset(pool: &Pool, now_ms: i64) -> ServiceResult<Option<i64>> {
    Ok(limits::read(pool, ENGINE).await?.into_iter().find(|r| r.window_key == WEEK).and_then(|r| r.resets_at).filter(|at| *at > now_ms))
}

#[derive(Default)]
struct Auth {
    checked_at: i64,
    /// None until a check ends; Some(None) when the program is not installed.
    found: Option<Option<AccountState>>,
    running: bool,
}

pub struct ClaudeReader {
    bin: String,
    auth: Arc<Mutex<Auth>>,
}

impl ClaudeReader {
    pub fn new(bin: String) -> Self {
        Self { bin, auth: Arc::default() }
    }

    /// Starts a check in the background when the last one is old; one at a time.
    fn refresh(&self, pool: &Pool, now_ms: i64) {
        {
            let mut auth = lock(&self.auth);
            if auth.running || (auth.found.is_some() && now_ms - auth.checked_at < AUTH_EVERY_MS) {
                return;
            }
            auth.running = true;
        }
        let (bin, shared, pool) = (self.bin.clone(), self.auth.clone(), pool.clone());
        tokio::spawn(async move {
            let found = check(&bin).await;
            if matches!(found, Some(AccountState::SignedOut { .. }))
                && let Err(e) = limits::delete(&pool, ENGINE).await
            {
                tracing::warn!(error = %e, "limit readings were not deleted");
            }
            *lock(&shared) = Auth { checked_at: now_ms, found: Some(found), running: false };
        });
    }
}

async fn check(bin: &str) -> Option<AccountState> {
    let run = tokio::process::Command::new(bin).args(["auth", "status"]).stdin(std::process::Stdio::null()).kill_on_drop(true).output();
    match tokio::time::timeout(AUTH_TIMEOUT, run).await {
        Ok(Ok(out)) => Some(parse_auth(out.status.code(), &String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(Err(e)) => Some(AccountState::Failed { message: e.to_string() }),
        Err(_) => Some(AccountState::Failed { message: format!("`claude auth status` took over {} s", AUTH_TIMEOUT.as_secs()) }),
    }
}

#[async_trait]
impl SignInReader for ClaudeReader {
    fn key(&self) -> &'static str {
        ENGINE
    }

    async fn read(&self, state: &AppState, now_ms: i64) -> Option<AccountUsage> {
        self.refresh(&state.pool, now_ms);
        let (checked_at, found) = {
            let auth = lock(&self.auth);
            (auth.checked_at, auth.found.clone())
        };
        if found == Some(None) {
            return None;
        }
        state.accounts.api_key.store(found == Some(Some(AccountState::ApiKey)), Ordering::Relaxed);
        let rows = match limits::read(&state.pool, ENGINE).await {
            Ok(rows) => rows,
            Err(e) => return Some(account(AccountState::Failed { message: e.to_string() }, Vec::new(), None)),
        };
        let read_at = rows.iter().map(|r| r.read_at).max();
        let auth = found.flatten();
        // A sign-out or an API key found after the last reading replaces it.
        if let Some(state @ (AccountState::SignedOut { .. } | AccountState::ApiKey)) = &auth
            && read_at.is_none_or(|at| at <= checked_at)
        {
            return Some(account(state.clone(), Vec::new(), None));
        }
        if read_at.is_some() {
            let windows = rows.into_iter().map(|r| LimitWindow { key: r.window_key, used_pct: r.used_pct, resets_at: r.resets_at }).collect();
            return Some(account(AccountState::Read, windows, read_at));
        }
        let state = match auth? {
            AccountState::Waiting if state.accounts.status_without_limits.load(Ordering::Relaxed) => AccountState::NotGiven,
            other => other,
        };
        Some(account(state, Vec::new(), None))
    }
}

fn account(state: AccountState, windows: Vec<LimitWindow>, read_at: Option<i64>) -> AccountUsage {
    AccountUsage { name: None, state, windows, read_at }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_status_line_gives_each_window_it_has_and_only_those() {
        let both = json!({"five_hour": {"used_percentage": 23.54, "resets_at": 1_738_425_600}, "seven_day": {"used_percentage": 41, "resets_at": 1_738_857_600}, "spend_limit": {"used_percentage": 62.8}});
        let windows = parse_claude_limits(&both);
        assert_eq!(windows.iter().map(|w| (w.key.as_str(), w.used_pct, w.resets_at)).collect::<Vec<_>>(), [("5h", 23.5, Some(1_738_425_600_000)), ("7d", 41.0, Some(1_738_857_600_000))]);
        assert_eq!(parse_claude_limits(&json!({"seven_day": {"used_percentage": 3}})).len(), 1);
        assert!(parse_claude_limits(&json!({})).is_empty() && parse_claude_limits(&json!({"five_hour": {}})).is_empty());
    }

    #[test]
    fn the_sign_in_check_maps_to_a_state() {
        let out = |method: &str| json!({"loggedIn": true, "authMethod": method, "email": "someone"}).to_string();
        assert_eq!(parse_auth(Some(1), "{}", ""), AccountState::SignedOut { how: "claude auth login".into() });
        assert_eq!(parse_auth(Some(0), &out("claude.ai"), ""), AccountState::Waiting);
        assert_eq!(parse_auth(Some(0), &out("oauth_token"), ""), AccountState::Waiting);
        assert_eq!(parse_auth(Some(0), &out("api_key"), ""), AccountState::ApiKey);
        assert_eq!(parse_auth(Some(0), &out("api_key_helper"), ""), AccountState::ApiKey);
        assert_eq!(parse_auth(Some(0), &out("third_party"), ""), AccountState::NotGiven);
        assert_eq!(parse_auth(Some(2), "", "\nbroken config\nmore"), AccountState::Failed { message: "broken config".into() });
        assert!(matches!(parse_auth(None, "", ""), AccountState::Failed { .. }));
    }
}
