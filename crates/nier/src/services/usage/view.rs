use crate::engine::profile::{USAGE_FAMILIES as ENGINES, profile_of};
use crate::services::ccflare::{PoolFamily, PoolStatus};
use crate::services::warming::GUARD_PERCENT;
use serde::Serialize;
use utoipa::ToSchema;

const AMBER_PERCENT: f64 = 60.0;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct UsageView {
    pub engines: Vec<EngineUsage>,
    /// "Usage bar and Stats" is unticked: the app shows neither.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct EngineUsage {
    pub key: String,
    pub label: String,
    pub from: UsageFrom,
    pub left_pct: Option<f64>,
    pub status: LeftStatus,
    pub why: Option<String>,
    pub accounts: Vec<AccountUsage>,
    pub pool: Option<PoolFamily>,
}

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageFrom {
    Pool,
    Proxy,
    SignIn,
}

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LeftStatus {
    Green,
    Amber,
    Red,
    Unknown,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct AccountUsage {
    pub name: Option<String>,
    pub state: AccountState,
    pub windows: Vec<LimitWindow>,
    pub read_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AccountState {
    Read,
    Waiting,
    SignedOut { how: String },
    ApiKey,
    NotGiven,
    Failed { message: String },
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct LimitWindow {
    pub key: String,
    pub used_pct: f64,
    pub resets_at: Option<i64>,
}

pub fn engine_rank(key: &str) -> usize {
    ENGINES.iter().position(|(k, _)| *k == key).unwrap_or(ENGINES.len())
}

pub fn engine_label(key: &str) -> String {
    if let Some((_, label)) = ENGINES.iter().find(|(k, _)| *k == key) {
        return (*label).to_string();
    }
    if let Some(profile) = profile_of(key) {
        return profile.label.to_string();
    }
    let mut chars = key.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl EngineUsage {
    pub fn of_accounts(key: &str, from: UsageFrom, accounts: Vec<AccountUsage>, now_ms: i64) -> Self {
        let label = engine_label(key);
        let why = why_of(&label, &accounts, now_ms);
        Self { key: key.into(), label, from, left_pct: left_of(&accounts, now_ms), status: status_of(&accounts, now_ms), why, accounts, pool: None }
    }

    pub fn of_pool(family: PoolFamily) -> Self {
        let status = match family.status {
            PoolStatus::Green => LeftStatus::Green,
            PoolStatus::Amber => LeftStatus::Amber,
            PoolStatus::Red => LeftStatus::Red,
        };
        let left_pct = family.forecast.as_ref().map(|f| (f.left_accounts * 100.0).max(0.0));
        Self { key: family.name.clone(), label: engine_label(&family.name), from: UsageFrom::Pool, left_pct, status, why: family.why.clone(), accounts: Vec::new(), pool: Some(family) }
    }
}

fn minutes(key: &str) -> i64 {
    match key {
        "5h" => 300,
        "7d" => 10_080,
        "month" => 43_200,
        other => other.strip_suffix('m').and_then(|n| n.parse().ok()).unwrap_or(0),
    }
}

fn stands(window: &LimitWindow, now_ms: i64) -> bool {
    window.resets_at.is_none_or(|at| at > now_ms)
}

/// The week's used share, else that of the longest window when the account has no week.
fn week_used(account: &AccountUsage, now_ms: i64) -> Option<f64> {
    if account.state != AccountState::Read {
        return None;
    }
    let window = account.windows.iter().find(|w| w.key == "7d").or_else(|| account.windows.iter().filter(|w| stands(w, now_ms)).max_by_key(|w| minutes(&w.key)))?;
    stands(window, now_ms).then_some(window.used_pct)
}

pub fn left_of(accounts: &[AccountUsage], now_ms: i64) -> Option<f64> {
    let left: Vec<f64> = accounts.iter().filter_map(|a| week_used(a, now_ms)).map(|used| (100.0 - used).max(0.0)).collect();
    (!left.is_empty()).then(|| left.iter().sum())
}

pub fn status_of(accounts: &[AccountUsage], now_ms: i64) -> LeftStatus {
    let used: Vec<f64> = accounts
        .iter()
        .filter_map(|a| {
            let week = week_used(a, now_ms)?;
            Some(a.windows.iter().filter(|w| w.key == "5h" && stands(w, now_ms)).map(|w| w.used_pct).fold(week, f64::max))
        })
        .collect();
    let Some(best) = used.iter().copied().reduce(f64::min) else {
        return LeftStatus::Unknown;
    };
    if used.len() < accounts.len() {
        LeftStatus::Amber
    } else if best >= GUARD_PERCENT {
        LeftStatus::Red
    } else if best >= AMBER_PERCENT {
        LeftStatus::Amber
    } else {
        LeftStatus::Green
    }
}

pub fn why_of(label: &str, accounts: &[AccountUsage], now_ms: i64) -> Option<String> {
    let uncounted: Vec<&AccountUsage> = accounts.iter().filter(|a| week_used(a, now_ms).is_none()).collect();
    let first = uncounted.first()?;
    if uncounted.len() < accounts.len() {
        let each: Vec<String> = uncounted
            .iter()
            .map(|a| {
                let name = a.name.as_deref().unwrap_or(label);
                if a.state == AccountState::Read { format!("{name} not read since its limits reset: not counted") } else { format!("{name} could not be read: not counted") }
            })
            .collect();
        return Some(each.join(", "));
    }
    Some(match &first.state {
        AccountState::Read if first.windows.is_empty() => "no limit was read".into(),
        AccountState::Read => "not read since the limits reset".into(),
        AccountState::Waiting => format!("signed in; {label} gives its limits with its next answer"),
        AccountState::SignedOut { how } => format!("signed out: run `{how}`"),
        AccountState::ApiKey => "API key: paid by use, no limit to show".into(),
        AccountState::NotGiven => "this sign-in gives no limits (a proxy, or a managed status line)".into(),
        AccountState::Failed { message } => format!("could not be read: {}", message.lines().next().unwrap_or_default()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn window(key: &str, used_pct: f64, resets_at: i64) -> LimitWindow {
        LimitWindow { key: key.into(), used_pct, resets_at: Some(resets_at) }
    }

    fn account(name: &str, state: AccountState, windows: Vec<LimitWindow>) -> AccountUsage {
        AccountUsage { name: Some(name.into()), state, windows, read_at: None }
    }

    fn week(name: &str, used: f64) -> AccountUsage {
        account(name, AccountState::Read, vec![window("7d", used, NOW + 1)])
    }

    fn engine(accounts: Vec<AccountUsage>) -> EngineUsage {
        EngineUsage::of_accounts("claude", UsageFrom::Proxy, accounts, NOW)
    }

    #[test]
    fn what_is_left_is_summed_over_any_number_of_accounts() {
        assert_eq!((engine(vec![]).left_pct, engine(vec![]).status, engine(vec![]).why), (None, LeftStatus::Unknown, None));
        assert_eq!(engine(vec![week("Nova", 38.0)]).left_pct, Some(62.0));
        assert_eq!(engine(vec![week("Nova", 60.0), week("Vega", 20.0)]).left_pct, Some(120.0));
        for count in [3, 6, 12] {
            let all = engine((0..count).map(|i| week(&format!("Lyra {i}"), 50.0)).collect());
            assert_eq!((all.left_pct, all.status, all.accounts.len()), (Some(50.0 * count as f64), LeftStatus::Green, count));
        }
        assert_eq!(engine(vec![week("Nova", 104.0), week("Vega", 70.0)]).left_pct, Some(30.0), "an account over its limit takes nothing from the others");
    }

    #[test]
    fn the_dot_follows_the_best_account_by_its_week_or_its_five_hours() {
        let status = |used: f64| engine(vec![week("Nova", used), week("Vega", 99.0)]).status;
        assert_eq!([status(59.0), status(60.0), status(89.0), status(90.0)], [LeftStatus::Green, LeftStatus::Amber, LeftStatus::Amber, LeftStatus::Red]);
        let busy = |name: &str| account(name, AccountState::Read, vec![window("5h", 95.0, NOW + 1), window("7d", 0.0, NOW + 1)]);
        assert_eq!(engine(vec![busy("Nova"), busy("Vega")]).status, LeftStatus::Red);
        assert_eq!(engine(vec![busy("Nova"), week("Vega", 0.0)]).status, LeftStatus::Green);
    }

    #[test]
    fn an_account_not_read_is_named_and_not_counted() {
        let lyra = account("Lyra", AccountState::Failed { message: "timeout\nsecond line".into() }, vec![]);
        let e = engine(vec![week("Nova", 10.0), week("Vega", 30.0), lyra]);
        assert_eq!((e.left_pct, e.status, e.why.as_deref()), (Some(160.0), LeftStatus::Amber, Some("Lyra could not be read: not counted")));
    }

    #[test]
    fn a_window_past_its_reset_is_left_out() {
        let past_week = account("Nova", AccountState::Read, vec![window("5h", 10.0, NOW + 1), window("7d", 40.0, NOW)]);
        let e = engine(vec![past_week.clone()]);
        assert_eq!((e.left_pct, e.status, e.why.as_deref(), e.accounts[0].windows.len()), (None, LeftStatus::Unknown, Some("not read since the limits reset"), 2));
        let e = engine(vec![past_week, week("Vega", 25.0)]);
        assert_eq!((e.left_pct, e.why.as_deref()), (Some(75.0), Some("Nova not read since its limits reset: not counted")));
        let past_hours = account("Nova", AccountState::Read, vec![window("5h", 99.0, NOW), window("7d", 40.0, NOW + 1)]);
        assert_eq!((engine(vec![past_hours.clone()]).left_pct, engine(vec![past_hours]).status), (Some(60.0), LeftStatus::Green));
        let no_week = account("Nova", AccountState::Read, vec![window("5h", 10.0, NOW + 1), window("month", 80.0, NOW + 1), window("90m", 5.0, NOW + 1)]);
        assert_eq!(engine(vec![no_week]).left_pct, Some(20.0), "without a week, the longest window");
    }

    #[test]
    fn each_state_without_a_figure_has_its_own_words_and_no_zero() {
        let states = [
            AccountState::SignedOut { how: "claude auth login".into() },
            AccountState::ApiKey,
            AccountState::Waiting,
            AccountState::NotGiven,
            AccountState::Failed { message: "timeout".into() },
        ];
        let said: Vec<String> = states
            .into_iter()
            .map(|state| {
                let e = engine(vec![AccountUsage { name: None, state, windows: vec![], read_at: None }]);
                assert_eq!((e.left_pct, e.status), (None, LeftStatus::Unknown));
                let json = serde_json::to_string(&e).unwrap();
                assert!(!json.contains('0'), "{json}");
                e.why.unwrap()
            })
            .collect();
        assert_eq!(said, ["signed out: run `claude auth login`", "API key: paid by use, no limit to show", "signed in; Claude gives its limits with its next answer", "this sign-in gives no limits (a proxy, or a managed status line)", "could not be read: timeout"]);
    }

    #[test]
    fn a_state_is_tagged_by_its_kind() {
        assert_eq!(serde_json::to_value(AccountState::Read).unwrap(), serde_json::json!({"kind": "read"}));
        assert_eq!(serde_json::to_value(AccountState::SignedOut { how: "codex login".into() }).unwrap(), serde_json::json!({"kind": "signed_out", "how": "codex login"}));
        assert_eq!(serde_json::to_value(UsageFrom::SignIn).unwrap(), serde_json::json!("sign_in"));
    }

    #[test]
    fn a_pool_family_keeps_its_fields_and_its_own_status() {
        let family = |name: &str| PoolFamily { name: name.into(), today_pct: 1.0, today_eur: 0.0, week_pct: 2.0, week_eur: 0.0, days: vec![], serving: 1, total: 1, on_credits: 0, banked: 0, caps: vec![], forecast: None, status: PoolStatus::Amber, why: Some("short".into()) };
        let e = EngineUsage::of_pool(family("codex"));
        assert_eq!((e.key.as_str(), e.label.as_str(), e.from, e.left_pct, e.status, e.why.as_deref()), ("codex", "OpenAI", UsageFrom::Pool, None, LeftStatus::Amber, Some("short")));
        assert_eq!(e.pool, Some(family("codex")));
        let mut keys = ["other", "antigravity", "codex", "claude"];
        keys.sort_by_key(|k| engine_rank(k));
        assert_eq!(keys.map(engine_label), ["Claude", "OpenAI", "Gemini", "Other"]);
    }
}
