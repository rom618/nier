use crate::util::said::{Said, said, shown};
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_said: Option<Said>,
    pub accounts: Vec<AccountUsage>,
    pub pool: Option<PoolFamily>,
    /// No account of this engine can answer, as far as the last reading says.
    pub none_available: bool,
    pub out: Vec<OutAccount>,
}

/// An account that cannot answer now: it is shown, and it counts for nothing in `left_pct`.
#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct OutAccount {
    pub name: Option<String>,
    pub reason: OutReason,
    /// When its limit resets; None when it does not come back by itself.
    pub until: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutReason {
    SignedOut { how: String },
    /// The usage service knows the account but does not list it among those it serves from.
    NotServing,
    Limit { window: String },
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
    NotServing,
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
    if key == "plugin" {
        return shown!("Plug-in agents").into();
    }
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
        let why_said = why_of(&label, &accounts, now_ms);
        let why = why_said.as_ref().map(|w| w.text.clone());
        let out: Vec<OutAccount> = accounts.iter().filter_map(|a| out_of(a, now_ms)).collect();
        let none_available = out.len() == accounts.len();
        Self { key: key.into(), label, from, left_pct: left_of(&accounts, now_ms), status: status_of(&accounts, now_ms), why, why_said, accounts, pool: None, none_available, out }
    }

    pub fn of_pool(family: PoolFamily) -> Self {
        let status = match family.status {
            PoolStatus::Green => LeftStatus::Green,
            PoolStatus::Amber => LeftStatus::Amber,
            PoolStatus::Red => LeftStatus::Red,
        };
        let left_pct = family.forecast.as_ref().map(|f| (f.left_accounts * 100.0).max(0.0));
        let none_available = family.total == 0 || family.serving == 0;
        Self { key: family.name.clone(), label: engine_label(&family.name), from: UsageFrom::Pool, left_pct, status, why: family.why.clone(), why_said: None, accounts: Vec::new(), none_available, out: Vec::new(), pool: Some(family) }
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

/// Signed out, not served by the usage service, or its 5 hours or week used up and not yet reset.
pub fn out_of(account: &AccountUsage, now_ms: i64) -> Option<OutAccount> {
    let (reason, until) = match &account.state {
        AccountState::SignedOut { how } => (OutReason::SignedOut { how: how.clone() }, None),
        AccountState::NotServing => (OutReason::NotServing, None),
        AccountState::Read => {
            let full = account.windows.iter().filter(|w| matches!(w.key.as_str(), "5h" | "7d") && w.used_pct >= 100.0 && stands(w, now_ms));
            let last = full.max_by_key(|w| w.resets_at.unwrap_or(i64::MAX))?;
            (OutReason::Limit { window: last.key.clone() }, last.resets_at)
        }
        _ => return None,
    };
    Some(OutAccount { name: account.name.clone(), reason, until })
}

/// The week's used share, else that of the longest window when the account has no week; None when the account cannot answer.
fn week_used(account: &AccountUsage, now_ms: i64) -> Option<f64> {
    if account.state != AccountState::Read || out_of(account, now_ms).is_some() {
        return None;
    }
    let window = account.windows.iter().find(|w| w.key == "7d").or_else(|| account.windows.iter().filter(|w| stands(w, now_ms)).max_by_key(|w| minutes(&w.key)))?;
    stands(window, now_ms).then_some(window.used_pct)
}

pub fn left_of(accounts: &[AccountUsage], now_ms: i64) -> Option<f64> {
    let left: Vec<f64> = accounts.iter().filter_map(|a| week_used(a, now_ms)).map(|used| (100.0 - used).max(0.0)).collect();
    (!left.is_empty()).then(|| left.iter().sum())
}

/// What stops an account first: the used share of its week or of its 5 hours, whichever is higher, and which.
fn tightest(account: &AccountUsage, now_ms: i64) -> Option<(f64, &'static str)> {
    let week = week_used(account, now_ms)?;
    let five = account.windows.iter().filter(|w| w.key == "5h" && stands(w, now_ms)).map(|w| w.used_pct).fold(f64::MIN, f64::max);
    Some(if five > week { (five, "5 hours") } else { (week, "week") })
}

fn best_of(accounts: &[AccountUsage], now_ms: i64) -> Option<(f64, &'static str)> {
    accounts.iter().filter_map(|a| tightest(a, now_ms)).min_by(|a, b| a.0.total_cmp(&b.0))
}

pub fn status_of(accounts: &[AccountUsage], now_ms: i64) -> LeftStatus {
    if accounts.iter().all(|a| out_of(a, now_ms).is_some()) {
        return LeftStatus::Red;
    }
    let Some((best, _)) = best_of(accounts, now_ms) else {
        return LeftStatus::Unknown;
    };
    if accounts.iter().any(|a| week_used(a, now_ms).is_none()) {
        LeftStatus::Amber
    } else if best >= GUARD_PERCENT {
        LeftStatus::Red
    } else if best >= AMBER_PERCENT {
        LeftStatus::Amber
    } else {
        LeftStatus::Green
    }
}

fn used_text(accounts: &[AccountUsage], now_ms: i64) -> Option<Said> {
    let (best, window) = best_of(accounts, now_ms).filter(|(best, _)| *best >= AMBER_PERCENT)?;
    let used = (best * 10.0).round() / 10.0;
    let five = window == "5 hours";
    Some(match accounts.len() {
        1 if five => said!("{used}% of the 5 hours is used", used = used),
        1 => said!("{used}% of the week is used", used = used),
        _ if best >= GUARD_PERCENT => said!("every account has used {guard}% or more of its 5 hours or week", guard = GUARD_PERCENT),
        _ if five => said!("the best account has used {used}% of its 5 hours", used = used),
        _ => said!("the best account has used {used}% of its week", used = used),
    })
}

pub fn why_of(label: &str, accounts: &[AccountUsage], now_ms: i64) -> Option<Said> {
    if accounts.is_empty() {
        return Some(Said::fixed(shown!("no account on the usage service: add one there or sign one in")));
    }
    let uncounted: Vec<&AccountUsage> = accounts.iter().filter(|a| week_used(a, now_ms).is_none()).collect();
    let Some(first) = uncounted.first() else {
        return used_text(accounts, now_ms);
    };
    if uncounted.len() < accounts.len() {
        let each: Vec<Said> = uncounted
            .iter()
            .map(|a| {
                let name = a.name.as_deref().unwrap_or(label);
                let what = match out_of(a, now_ms).map(|o| o.reason) {
                    Some(OutReason::SignedOut { .. }) => shown!("signed out"),
                    Some(OutReason::NotServing) => shown!("not serving"),
                    Some(OutReason::Limit { .. }) => shown!("at its limit"),
                    None if a.state == AccountState::Read => shown!("not read since its limits reset"),
                    None => shown!("could not be read"),
                };
                said!("{name} {what}: not counted", name = name, what = Said::fixed(what))
            })
            .collect();
        return Some(Said::list(each));
    }
    let out: Vec<OutAccount> = accounts.iter().filter_map(|a| out_of(a, now_ms)).collect();
    if accounts.len() > 1 && out.len() == accounts.len() {
        return Some(Said::fixed(shown!("no account available")));
    }
    if let Some(OutReason::Limit { window }) = out.first().map(|o| &o.reason) {
        return Some(Said::fixed(if window == "5h" { shown!("the 5-hour limit is reached") } else { shown!("the weekly limit is reached") }));
    }
    Some(match &first.state {
        AccountState::Read if first.windows.is_empty() => Said::fixed(shown!("no limit was read")),
        AccountState::Read => Said::fixed(shown!("not read since the limits reset")),
        AccountState::Waiting => said!("signed in; {label} gives its limits with its next answer", label = label),
        AccountState::SignedOut { how } => said!("signed out: run `{how}`", how = how),
        AccountState::ApiKey => Said::fixed(shown!("API key: paid by use, no limit to show")),
        AccountState::NotGiven => Said::fixed(shown!("this sign-in gives no limits (a proxy, or a managed status line)")),
        AccountState::NotServing => Said::fixed(shown!("not serving: the usage service does not list it among its live accounts")),
        AccountState::Failed { message } => said!("could not be read: {error}", error = message.lines().next().unwrap_or_default()),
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
        let nobody = engine(vec![]);
        assert_eq!((nobody.left_pct, nobody.status, nobody.none_available, nobody.why.as_deref()), (None, LeftStatus::Red, true, Some("no account on the usage service: add one there or sign one in")));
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
    fn an_account_that_cannot_serve_is_named_with_why_and_not_counted() {
        let spent = account("Vega", AccountState::Read, vec![window("5h", 100.0, NOW + 5), window("7d", 30.0, NOW + 9)]);
        let out = account("Lyra", AccountState::SignedOut { how: "claude auth login".into() }, vec![]);
        let gone = account("Orion", AccountState::NotServing, vec![]);
        let e = engine(vec![week("Nova", 10.0), spent.clone(), out.clone(), gone]);
        assert_eq!((e.left_pct, e.status, e.none_available), (Some(90.0), LeftStatus::Amber, false));
        assert_eq!(e.why.as_deref(), Some("Vega at its limit: not counted, Lyra signed out: not counted, Orion not serving: not counted"));
        let said: Vec<_> = e.out.iter().map(|o| (o.name.as_deref(), o.reason.clone(), o.until)).collect();
        assert_eq!(said, [(Some("Vega"), OutReason::Limit { window: "5h".into() }, Some(NOW + 5)), (Some("Lyra"), OutReason::SignedOut { how: "claude auth login".into() }, None), (Some("Orion"), OutReason::NotServing, None)]);
        let e = engine(vec![spent, out]);
        assert_eq!((e.left_pct, e.status, e.none_available, e.why.as_deref()), (None, LeftStatus::Red, true, Some("no account available")));
        let reset = account("Vega", AccountState::Read, vec![window("5h", 100.0, NOW), window("7d", 30.0, NOW + 9)]);
        assert!(engine(vec![reset]).out.is_empty(), "a limit whose reset has passed holds nobody back");
    }

    #[test]
    fn an_orange_or_red_from_usage_says_why() {
        let five = |used: f64| account("Nova", AccountState::Read, vec![window("5h", used, NOW + 1), window("7d", 10.0, NOW + 1)]);
        let why = |accounts: Vec<AccountUsage>| engine(accounts).why;
        assert_eq!(why(vec![week("Nova", 59.0)]), None);
        assert_eq!(why(vec![week("Nova", 72.0)]).as_deref(), Some("72% of the week is used"));
        assert_eq!(why(vec![five(91.5)]).as_deref(), Some("91.5% of the 5 hours is used"));
        assert_eq!(why(vec![week("Nova", 72.0), week("Vega", 88.0)]).as_deref(), Some("the best account has used 72% of its week"));
        assert_eq!(why(vec![five(65.0), week("Vega", 99.0)]).as_deref(), Some("the best account has used 65% of its 5 hours"));
        assert_eq!(why(vec![week("Nova", 92.0), five(95.0)]).as_deref(), Some("every account has used 90% or more of its 5 hours or week"));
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
                let signed_out = matches!(e.accounts[0].state, AccountState::SignedOut { .. });
                let (status, none) = if signed_out { (LeftStatus::Red, true) } else { (LeftStatus::Unknown, false) };
                assert_eq!((e.left_pct, e.status, e.none_available), (None, status, none));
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
        assert!(!e.none_available);
        for (serving, total) in [(0, 0), (0, 3)] {
            let e = EngineUsage::of_pool(PoolFamily { serving, total, ..family("claude") });
            assert!(e.none_available, "{serving} of {total}");
        }
        let mut keys = ["other", "antigravity", "codex", "claude"];
        keys.sort_by_key(|k| engine_rank(k));
        assert_eq!(keys.map(engine_label), ["Claude", "OpenAI", "Gemini", "Other"]);
    }
}
