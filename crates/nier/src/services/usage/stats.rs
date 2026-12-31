use crate::util::said::shown;
use crate::AppState;
use crate::db::warmups as q;
pub use crate::db::warmups::WarmupRow;
use crate::engine::profile::METER_KINDS;
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::worker::token_weight;
use crate::services::usage::account_page::{AccountInput, DayUsage, TopicPoints, claude_group};
use crate::services::usage::day_points::{DAYS, DayCache};
use crate::services::usage::{AccountState, AccountUsage, EngineUsage, JsonApi, LimitWindow, Limits, StatsGroup, StatsPage, StatsView, TopicCost, UsageFrom, UsageSource};
use crate::util::sync::lock;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use utoipa::ToSchema;

pub struct Meter {
    api: Arc<dyn JsonApi>,
    days: DayCache,
    /// The engines besides Claude of the last account list the meter gave.
    others: Mutex<Vec<&'static str>>,
}

impl Meter {
    pub fn new(api: Arc<dyn JsonApi>) -> Self {
        Self { api, days: DayCache::default(), others: Mutex::new(Vec::new()) }
    }

    fn other_engines(&self, settings: &Result<Vec<Value>, String>, now_ms: i64) -> Vec<EngineUsage> {
        let mut known = lock(&self.others);
        let found: Vec<(&'static str, Vec<AccountUsage>)> = match settings {
            Ok(list) => METER_KINDS.iter().map(|(kind, key)| (*key, accounts_of_kind(list, kind, now_ms))).filter(|(_, accounts)| !accounts.is_empty()).collect(),
            Err(why) => {
                let failed = AccountUsage { name: None, state: AccountState::Failed { message: format!("the usage service did not give its accounts: {why}") }, windows: Vec::new(), read_at: None };
                known.iter().map(|key| (*key, vec![failed.clone()])).collect()
            }
        };
        *known = found.iter().map(|(key, _)| *key).collect();
        found.into_iter().map(|(key, accounts)| EngineUsage::of_accounts(key, UsageFrom::Proxy, accounts, now_ms)).collect()
    }
}

#[async_trait]
impl UsageSource for Meter {
    fn name(&self) -> &'static str {
        "meter"
    }
    async fn usage(&self, _: &AppState, now_ms: i64) -> ServiceResult<Vec<EngineUsage>> {
        let settings = account_settings(self.api.as_ref()).await;
        let claude = accounts(self.api.as_ref(), settings.as_deref().unwrap_or_default(), now_ms).await?;
        let mut engines = vec![EngineUsage::of_accounts("claude", UsageFrom::Proxy, claude, now_ms)];
        engines.extend(self.other_engines(&settings, now_ms));
        Ok(engines)
    }
    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView> {
        let groups = stats(self.api.as_ref(), &self.days, state, now_ms as f64).await?;
        Ok(StatsView::Stats { page: StatsPage { group_label: shown!("Engine family").into(), groups, pending: false } })
    }
    async fn thread_accounts(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<ThreadAccount>> {
        thread_accounts(self.api.as_ref(), state, now_ms).await
    }
    async fn topic_cost(&self, state: &AppState, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost> {
        Ok(TopicCost::Points(topic_points(self.api.as_ref(), state, topic_id, now_ms).await?))
    }
    async fn limits(&self, now_ms: i64) -> Result<Limits, String> {
        let body = self.api.get("/api/statusline").await?;
        let Some(doc) = crate::services::warming::limits_from_statusline(&body, now_ms) else {
            let settings = account_settings(self.api.as_ref()).await.unwrap_or_default();
            let accounts = accounts(self.api.as_ref(), &settings, now_ms).await.map_err(|e| e.to_string())?;
            if EngineUsage::of_accounts("claude", UsageFrom::Proxy, accounts, now_ms).none_available {
                return Ok(Limits { refuse: Some("no account of the meter is available".into()), exhausted: true });
            }
            return Err("no pool limits in the answer".into());
        };
        Ok(Limits { refuse: (!crate::services::warming::guards_allow(&doc.to_string(), now_ms / 1000)).then(|| "a pool window of the meter is at 90% or more".to_string()), exhausted: body.pointer("/pool/live").and_then(Value::as_i64) == Some(0) })
    }
    fn limits_file_fallback(&self) -> bool {
        true
    }
    fn engines(&self) -> &'static [&'static str] {
        &["claude"]
    }
    fn also_holds(&self) -> &'static [&'static str] {
        &["antigravity"]
    }
}

fn f(v: &Value, path: &str) -> f64 {
    v.pointer(path).and_then(Value::as_f64).unwrap_or(0.0)
}

async fn ledger(api: &dyn JsonApi) -> ServiceResult<Value> {
    api.get("/api/agent/ledger?month=current").await.map_err(|e| ServiceError::Internal(format!("meter: {e}")))
}

fn window(key: &str, w: Option<&Value>) -> Option<LimitWindow> {
    let w = w?;
    let p = w.get("usedPct").and_then(Value::as_f64)?;
    let resets_at = w.get("resetAt").and_then(Value::as_str).and_then(crate::engine::claude_code::transcript::parse_timestamp_ms);
    Some(LimitWindow { key: key.into(), used_pct: (p * 10.0).round() / 10.0, resets_at })
}

fn time_at(v: &Value, path: &str) -> Option<i64> {
    v.pointer(path).and_then(Value::as_f64).map(|ms| ms as i64)
}

/// Every account of the meter with its kind, its switches and its two windows.
async fn account_settings(api: &dyn JsonApi) -> Result<Vec<Value>, String> {
    let body = api.get("/api/agent/accounts").await?;
    Ok(body.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// Paused or closed by hand on the meter.
fn switched_off(account: &Value) -> bool {
    ["paused", "closed"].iter().any(|key| account.get(key).and_then(Value::as_bool) == Some(true))
}

fn accounts_of_kind(settings: &[Value], kind: &str, now_ms: i64) -> Vec<AccountUsage> {
    let text = |a: &Value, key: &str| a.get(key).and_then(Value::as_str).map(String::from);
    let mine = settings.iter().filter(|a| text(a, "kind").as_deref() == Some(kind) && !switched_off(a));
    mine.map(|a| {
        let suspended = a.get("suspended").is_some_and(|s| !s.is_null());
        let windows = if suspended { Vec::new() } else { [("5h", "fiveHour"), ("7d", "sevenDay")].into_iter().filter_map(|(key, field)| idle_window(key, a.get(field), now_ms)).collect() };
        AccountUsage { name: text(a, "name"), state: if suspended { AccountState::NotServing } else { AccountState::Read }, windows, read_at: None }
    })
    .collect()
}

/// The meter reads these accounts only when they serve: a window past its reset has had no use since.
fn idle_window(key: &str, w: Option<&Value>, now_ms: i64) -> Option<LimitWindow> {
    let resets_at = w?.get("resetAt").and_then(Value::as_str).and_then(crate::engine::claude_code::transcript::parse_timestamp_ms);
    if resets_at.is_some_and(|at| at <= now_ms) {
        return Some(LimitWindow { key: key.into(), used_pct: 0.0, resets_at: None });
    }
    window(key, w)
}

async fn accounts(api: &dyn JsonApi, settings: &[Value], now_ms: i64) -> ServiceResult<Vec<AccountUsage>> {
    let ledger = ledger(api).await?;
    let statusline = api.get("/api/statusline").await.ok();
    let listed = statusline.as_ref().and_then(|s| s.pointer("/pool/accounts")).and_then(Value::as_array);
    let live: Vec<Value> = listed.cloned().unwrap_or_default();
    let name_in = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let mut out = Vec::new();
    let held = ledger.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default();
    for a in &held {
        let name = name_in(a, "account");
        let live_acc = live.iter().find(|l| name_in(l, "name") == name);
        if listed.is_some() && live_acc.is_none() {
            if settings.iter().any(|a| name_in(a, "name") == name && switched_off(a)) {
                continue;
            }
            out.push(AccountUsage { name: Some(name), state: AccountState::NotServing, windows: Vec::new(), read_at: Some(now_ms) });
            continue;
        }
        let mut windows = Vec::new();
        windows.extend(window("5h", live_acc.and_then(|l| l.get("fiveHour"))));
        match window("7d", live_acc.and_then(|l| l.get("sevenDay"))) {
            Some(w) => windows.push(w),
            None => windows.push(LimitWindow { key: "7d".into(), used_pct: f(a, "/runningWindow/usedPct"), resets_at: time_at(a, "/runningWindow/resetAt") }),
        }
        let capacity = f(a, "/month/capacityPoints");
        if capacity > 0.0 {
            windows.push(LimitWindow { key: "month".into(), used_pct: (f(a, "/month/usedPoints") / capacity * 1000.0).round() / 10.0, resets_at: time_at(a, "/month/end") });
        }
        out.push(AccountUsage { name: Some(name), state: AccountState::Read, windows, read_at: Some(now_ms) });
    }
    for l in &live {
        let name = name_in(l, "name");
        if held.iter().any(|a| name_in(a, "account") == name) {
            continue;
        }
        let windows = [window("5h", l.get("fiveHour")), window("7d", l.get("sevenDay"))].into_iter().flatten().collect();
        out.push(AccountUsage { name: Some(name), state: AccountState::Read, windows, read_at: Some(now_ms) });
    }
    Ok(out)
}

pub const ACCOUNT_TTL_MS: i64 = 60_000;
const ACCOUNT_WINDOW_MS: i64 = 48 * 3_600_000;
const NARROW_MS: i64 = 60_000;

#[derive(Default)]
pub struct AccountCache {
    map: std::sync::Mutex<HashMap<String, (i64, Option<String>, Option<i64>)>>,
    routes: std::sync::Mutex<HashMap<String, (i64, RouteInfo)>>,
    pub limits: std::sync::Mutex<Option<(i64, Limits)>>,
    pub reported: std::sync::Mutex<Option<(i64, crate::services::model::worker::RateLimits)>>,
    /// The last 7 days of warm-ups cost less than their share of Claude Code's turns; false until computed.
    pub warm_within_share: std::sync::atomic::AtomicBool,
    pub offline_at: std::sync::atomic::AtomicI64,
    /// A Claude Code answer came with a status line that had no limits.
    pub status_without_limits: std::sync::atomic::AtomicBool,
    /// The last check of Claude's sign-in found an API key.
    pub api_key: std::sync::atomic::AtomicBool,
    /// The plan the last Codex conversation was told, `apiKey` for a key.
    pub codex_plan: std::sync::Mutex<Option<String>>,
}

impl AccountCache {
    pub fn expire_routes(&self) {
        self.routes.lock().unwrap().clear();
    }
}

pub const ROUTE_TTL_MS: i64 = 30_000;
const ROUTE_IDS_MAX: usize = 50;
const ROUTE_REASONS: [&str; 5] = ["sticky", "current_limited", "sticky_expired", "new_session", "no_account"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteInfo {
    pub current: Option<String>,
    pub next: Option<String>,
    pub reason: Option<String>,
    pub sticky_until: Option<i64>,
}

pub fn parse_route(body: &Value) -> HashMap<String, RouteInfo> {
    let text = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).map(str::to_string);
    let mut out = HashMap::new();
    for s in body.get("sessions").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = s.get("session").and_then(Value::as_str) else { continue };
        out.insert(
            id.to_string(),
            RouteInfo {
                current: text(s, "current"),
                next: text(s, "next"),
                reason: text(s, "reason").filter(|r| ROUTE_REASONS.contains(&r.as_str())),
                sticky_until: s.get("stickyUntil").and_then(Value::as_i64),
            },
        );
    }
    out
}

async fn routes_for(api: &dyn JsonApi, state: &AppState, ids: &[String], now: i64) -> HashMap<String, RouteInfo> {
    let stale: Vec<String> = {
        let cache = state.accounts.routes.lock().unwrap();
        let mut v: Vec<String> = ids.iter().filter(|s| cache.get(*s).is_none_or(|(at, _)| now - at >= ROUTE_TTL_MS)).cloned().collect();
        v.sort();
        v.dedup();
        v
    };
    let mut found: HashMap<String, RouteInfo> = HashMap::new();
    for chunk in stale.chunks(ROUTE_IDS_MAX) {
        if let Ok(body) = api.get(&format!("/api/agent/usage/route?sessions={}", chunk.join(","))).await {
            found.extend(parse_route(&body));
        }
    }
    let mut cache = state.accounts.routes.lock().unwrap();
    for id in &stale {
        cache.insert(id.clone(), (now, found.get(id).cloned().unwrap_or_default()));
    }
    ids.iter().map(|id| (id.clone(), cache.get(id).map(|(_, r)| r.clone()).unwrap_or_default())).collect()
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ThreadAccount {
    pub thread_id: i64,
    pub account: Option<String>,
    pub last_at: Option<i64>,
    pub next: Option<String>,
    pub reason: Option<String>,
    pub sticky_until: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum Served {
    One(String, Option<i64>),
    Several(i64),
    Nobody,
}

pub fn served_by(session: &Value) -> Served {
    if let Some(name) = session.get("currentAccount").and_then(Value::as_str) {
        return Served::One(name.to_string(), session.get("lastAt").and_then(Value::as_i64));
    }
    let names: Vec<&str> = session.get("accounts").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let last = session.get("lastAt").and_then(Value::as_i64);
    match (names.as_slice(), last) {
        ([], _) => Served::Nobody,
        ([one], _) => Served::One((*one).to_string(), last),
        (_, Some(at)) => Served::Several(at),
        (many, None) => Served::One(many[0].to_string(), None),
    }
}

async fn sessions_since(api: &dyn JsonApi, ids: &[String], from: i64) -> Result<Vec<Value>, String> {
    let body = api.get(&format!("/api/agent/usage/sessions?ids={}&from={from}", ids.join(","))).await?;
    Ok(body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default())
}

pub async fn thread_accounts(api: &dyn JsonApi, state: &AppState, now: i64) -> ServiceResult<Vec<ThreadAccount>> {
    let rows = crate::db::workers::latest_sessions(&state.pool).await?;
    let stale: Vec<String> = {
        let cache = state.accounts.map.lock().unwrap();
        let mut ids: Vec<String> = rows.iter().filter(|(_, s)| cache.get(s).is_none_or(|(at, _, _)| now - at >= ACCOUNT_TTL_MS)).map(|(_, s)| s.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    let mut found: HashMap<String, (Option<String>, Option<i64>)> = HashMap::new();
    for chunk in stale.chunks(100) {
        for s in sessions_since(api, chunk, now - ACCOUNT_WINDOW_MS).await.map_err(|e| ServiceError::Internal(format!("meter: {e}")))? {
            let Some(id) = s.get("sessionId").and_then(Value::as_str) else { continue };
            let result = match served_by(&s) {
                Served::One(name, last) => (Some(name), last),
                Served::Nobody => (None, None),
                Served::Several(at) => {
                    let narrow = sessions_since(api, &[id.to_string()], at - NARROW_MS).await.ok().and_then(|v| v.into_iter().next());
                    match narrow.map(|n| served_by(&n)) {
                        Some(Served::One(name, last)) => (Some(name), last.or(Some(at))),
                        _ => (None, Some(at)),
                    }
                }
            };
            found.insert(id.to_string(), result);
        }
    }
    {
        let mut cache = state.accounts.map.lock().unwrap();
        for id in &stale {
            let (account, last) = found.get(id).cloned().unwrap_or((None, None));
            cache.insert(id.clone(), (now, account, last));
        }
    }
    let session_ids: Vec<String> = rows.iter().map(|(_, s)| s.clone()).collect();
    let routes = routes_for(api, state, &session_ids, now).await;
    let cache = state.accounts.map.lock().unwrap();
    Ok(rows.into_iter().map(|(thread_id, s)| {
        let (_, account, last_at) = cache.get(&s).cloned().unwrap_or((0, None, None));
        let route = routes.get(&s).cloned().unwrap_or_default();
        ThreadAccount { thread_id, account: account.or(route.current), last_at, next: route.next, reason: route.reason, sticky_until: route.sticky_until }
    }).collect())
}

pub fn has_usage(session: &Value) -> bool {
    f(session, "/points") > 0.0 || f(session, "/requests") > 0.0
}

pub const TOPIC_COST_DAYS: i64 = 35;

pub async fn topic_sessions(state: &AppState, topic_id: i64, from: i64) -> ServiceResult<Vec<String>> {
    let mut ids: Vec<String> = q::sessions_by_topic(&state.pool, from).await?.into_iter().filter(|(t, _)| *t == topic_id).map(|(_, s)| s).collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub async fn topic_points(api: &dyn JsonApi, state: &AppState, topic_id: i64, now: i64) -> ServiceResult<f64> {
    let from = now - TOPIC_COST_DAYS * 86_400_000;
    let ids = topic_sessions(state, topic_id, from).await?;
    let mut total = 0.0;
    for chunk in ids.chunks(100) {
        let path = format!("/api/agent/usage/sessions?ids={}&from={from}", chunk.join(","));
        let body = api.get(&path).await.map_err(|e| ServiceError::Internal(format!("meter: {e}")))?;
        for s in body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default() {
            total += f(&s, "/points");
        }
    }
    Ok(total)
}

fn account_share(s: &Value, label: Option<&str>) -> Option<(f64, [f64; 3])> {
    let models = |v: &Value| [f(v, "/byModel/opus/points"), f(v, "/byModel/sonnet/points"), f(v, "/byModel/haiku/points")];
    let Some(label) = label else { return Some((f(s, "/points"), models(s))) };
    if let Some(list) = s.get("byAccount").and_then(Value::as_array) {
        let a = list.iter().find(|a| a.get("account").and_then(Value::as_str) == Some(label))?;
        return Some((f(a, "/points"), models(a)));
    }
    let first = s.get("accounts").and_then(Value::as_array).and_then(|v| v.first()).and_then(Value::as_str);
    (first == Some(label)).then(|| (f(s, "/points"), models(s)))
}

pub struct Weights {
    pub real: f64,
    pub warm: f64,
}

pub async fn session_weights(state: &AppState) -> ServiceResult<HashMap<String, Weights>> {
    let mut m: HashMap<String, Weights> = HashMap::new();
    for r in q::real_usage_by_session(&state.pool).await? {
        m.entry(r.session_id.clone()).or_insert(Weights { real: 0.0, warm: 0.0 }).real += token_weight(r.input, r.cache_write, r.cache_read, r.output);
    }
    for r in q::warm_usage_by_session(&state.pool).await? {
        m.entry(r.session_id.clone()).or_insert(Weights { real: 0.0, warm: 0.0 }).warm = token_weight(r.input, 0, r.cache_read, r.output);
    }
    Ok(m)
}

pub async fn stats(api: &dyn JsonApi, day_cache: &DayCache, state: &AppState, now_ms: f64) -> ServiceResult<Vec<StatsGroup>> {
    let ledger = ledger(api).await?;
    let accounts = ledger.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default();
    let slots: Vec<Option<&Value>> = if accounts.is_empty() { vec![None] } else { accounts.iter().map(Some).collect() };
    let week_ms = 7.0 * 86_400_000.0;
    let starts: Vec<i64> = slots.iter().map(|a| a.and_then(|a| a.pointer("/runningWindow/start")).and_then(Value::as_f64).unwrap_or(now_ms - week_ms) as i64).collect();
    let since = starts.iter().copied().min().unwrap_or(now_ms as i64 - week_ms as i64);
    let topics: HashMap<i64, String> = crate::db::topics::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
    let by_topic = q::sessions_by_topic(&state.pool, since).await?;
    let mut session_ids: Vec<String> = by_topic.iter().map(|(_, s)| s.clone()).collect();
    session_ids.sort();
    session_ids.dedup();
    let weights = session_weights(state).await?;
    let topic_of_session: HashMap<&String, i64> = by_topic.iter().map(|(t, s)| (s, *t)).collect();
    let mut by_start: HashMap<i64, HashMap<String, Value>> = HashMap::new();
    for start in &starts {
        if by_start.contains_key(start) {
            continue;
        }
        let mut info = HashMap::new();
        for chunk in session_ids.chunks(200) {
            let path = format!("/api/agent/usage/sessions?ids={}&from={start}", chunk.join(","));
            let body = api.get(&path).await.map_err(|e| ServiceError::Internal(format!("meter: {e}")))?;
            for s in body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default() {
                if let Some(id) = s.get("sessionId").and_then(Value::as_str) {
                    info.insert(id.to_string(), s.clone());
                }
            }
        }
        by_start.insert(*start, info);
    }
    let days = read_days(api, day_cache, state, now_ms as i64, &topics).await?;
    let mut inputs = Vec::new();
    for (a, start) in slots.iter().copied().zip(&starts) {
        let label = a.map(|a| a.get("account").and_then(Value::as_str).unwrap_or(""));
        let rows = topic_points_of(label, by_start.get(start), &topic_of_session, &topics, &weights);
        let elsewhere = match label {
            Some(label) => outside_meter(api, label, *start).await,
            None => None,
        };
        inputs.push(AccountInput { ledger: a, rows, elsewhere });
    }
    Ok(vec![claude_group(inputs, since, days.as_ref())])
}

/// None when the totals call fails or an account comes without the figure: the split of the use outside Nier is then unknown.
async fn outside_meter(api: &dyn JsonApi, label: &str, start: i64) -> Option<f64> {
    let totals = api.get(&format!("/api/agent/usage/totals?account={}&from={start}", label.replace(' ', "%20"))).await.ok()?;
    let found = totals.get("accounts").and_then(Value::as_array).and_then(|v| v.iter().find(|x| x.get("account").and_then(Value::as_str) == Some(label)));
    found.map_or(Some(0.0), |x| x.pointer("/outsideMeter/points").and_then(Value::as_f64))
}

/// None when one of the per-day calls fails: the page then has no day table.
async fn read_days(api: &dyn JsonApi, cache: &DayCache, state: &AppState, now: i64, topics: &HashMap<i64, String>) -> ServiceResult<Option<DayUsage>> {
    let midnights = crate::db::item_wake::local_midnights(&state.pool, now, DAYS as i64).await?;
    let by_topic = q::sessions_by_topic(&state.pool, midnights.first().copied().unwrap_or(now)).await?;
    let topic_of_session: HashMap<String, String> = by_topic.into_iter().filter_map(|(t, s)| Some((s, topics.get(&t)?.clone()))).collect();
    let mut ids: Vec<String> = topic_of_session.keys().cloned().collect();
    ids.sort();
    match cache.read(api, &ids, &midnights, now).await {
        Ok(sessions) => Ok(Some(DayUsage { midnights, sessions, topic_of_session })),
        Err(e) => {
            tracing::warn!(error = %e, "per-day usage read failed");
            Ok(None)
        }
    }
}

fn topic_points_of(label: Option<&str>, sessions: Option<&HashMap<String, Value>>, topic_of_session: &HashMap<&String, i64>, topics: &HashMap<i64, String>, weights: &HashMap<String, Weights>) -> Vec<TopicPoints> {
    let mut rows: HashMap<String, TopicPoints> = HashMap::new();
    for (id, s) in sessions.into_iter().flatten() {
        if !has_usage(s) {
            continue;
        }
        let Some((points, models)) = account_share(s, label) else { continue };
        let Some(topic) = topic_of_session.get(id).and_then(|t| topics.get(t)) else { continue };
        let (real_w, warm_w) = weights.get(id).map(|w| (w.real, w.warm)).unwrap_or((0.0, 0.0));
        let total_w = real_w + warm_w;
        let row = rows.entry(topic.clone()).or_insert_with(|| TopicPoints { name: topic.clone(), ..Default::default() });
        row.points += points;
        for (m, add) in row.models.iter_mut().zip(models) {
            *m += add;
        }
        if total_w > 0.0 {
            row.warm_points += points * warm_w / total_w;
        }
    }
    let mut out: Vec<TopicPoints> = rows.into_values().collect();
    out.sort_by(|x, y| y.points.partial_cmp(&x.points).unwrap_or(std::cmp::Ordering::Equal));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_with_requests_counts_before_the_meter_attributes_points_to_it() {
        assert!(has_usage(&serde_json::json!({"points": 0, "requests": 3})));
        assert!(has_usage(&serde_json::json!({"points": 1.5})));
        assert!(!has_usage(&serde_json::json!({"points": 0, "requests": 0, "accounts": []})));
        assert!(!has_usage(&serde_json::json!({})));
    }

    #[test]
    fn token_weights_follow_the_measured_meter() {
        assert_eq!(token_weight(100, 0, 0, 0), 100.0);
        assert!((token_weight(0, 100, 0, 0) - 119.0).abs() < 1e-9);
        assert!((token_weight(0, 0, 1000, 0) - 26.0).abs() < 1e-9);
        assert!((token_weight(0, 0, 0, 100) - 565.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn served_by_reads_the_account_list_and_last_request() {
        assert_eq!(served_by(&json!({"accounts": ["Account A"], "lastAt": 5})), Served::One("Account A".into(), Some(5)));
        assert_eq!(served_by(&json!({"accounts": ["Account A", "Account B"], "lastAt": 9})), Served::Several(9));
        assert_eq!(served_by(&json!({"accounts": []})), Served::Nobody);
        assert_eq!(served_by(&json!({"accounts": ["A", "B"]})), Served::One("A".into(), None));
        assert_eq!(served_by(&json!({"accounts": ["A", "B"], "currentAccount": "B", "lastAt": 3})), Served::One("B".into(), Some(3)));
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_route_maps_each_reason_and_drops_unknown_ones() {
        let body = json!({"now": 1, "sessions": [
            {"session": "a", "current": "Account A", "next": "Account A", "reason": "sticky", "stickyUntil": 99},
            {"session": "b", "current": "Account B", "next": "Account A", "reason": "current_limited", "stickyUntil": null},
            {"session": "c", "current": "Account A", "next": "Account B", "reason": "sticky_expired"},
            {"session": "d", "current": null, "next": "Account A", "reason": "new_session"},
            {"session": "e", "current": null, "next": null, "reason": "no_account"},
            {"session": "f", "current": "Account A", "next": "Account A", "reason": "something_new"},
            {"current": "Account A"}
        ]});
        let m = parse_route(&body);
        assert_eq!(m.len(), 6);
        let r = |id: &str| m[id].clone();
        assert_eq!(r("a"), RouteInfo { current: Some("Account A".into()), next: Some("Account A".into()), reason: Some("sticky".into()), sticky_until: Some(99) });
        assert_eq!((r("b").next, r("b").reason, r("b").sticky_until), (Some("Account A".into()), Some("current_limited".into()), None));
        assert_eq!(r("c").reason.as_deref(), Some("sticky_expired"));
        assert_eq!((r("d").current, r("d").reason.as_deref()), (None, Some("new_session")));
        assert_eq!((r("e").next, r("e").reason.as_deref()), (None, Some("no_account")));
        assert_eq!(r("f").reason, None);
    }

    #[test]
    fn parse_route_of_an_unexpected_body_is_empty() {
        assert!(parse_route(&json!({"error": "x"})).is_empty());
        assert!(parse_route(&json!(null)).is_empty());
    }
}
