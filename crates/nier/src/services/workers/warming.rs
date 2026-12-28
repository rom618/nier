use crate::AppState;
use crate::db::warmups::{self as q, NewWarmup, WarmupRow};
use crate::db::{now_ms, topics as topics_q};
use crate::engine::EngineKind;
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::worker::{RateLimits, token_weight};
use crate::services::workers::Running;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const MIN_WARM_TOKENS: i64 = 50_000;
pub const LARGE_TOKENS: i64 = 200_000;
pub const CACHE_TTL_MS: i64 = 60 * 60 * 1000;
pub const WARM_EVERY_MS: i64 = 55 * 60 * 1000;
pub const WARM_LATEST_MS: i64 = 58 * 60 * 1000;
pub const SUMMARY_MARGIN_MS: i64 = 5 * 60 * 1000;
pub const MEDIUM_EXTRA_MS: i64 = 60 * 60 * 1000;
pub const LARGE_EXTRA_MS: i64 = 4 * 60 * 60 * 1000;
pub const CEILING_MS: i64 = 8 * 60 * 60 * 1000;
pub const GUARD_PERCENT: f64 = 90.0;
pub const LIMITS_MAX_AGE_SECS: i64 = 900;
pub const REPORTED_GUARD_PERCENT: f64 = 80.0;
pub const REPORTED_MAX_AGE_MS: i64 = 60 * 60 * 1000;
pub const REPORTED_MAX_WINDOW_MS: i64 = 2 * 60 * 60 * 1000;
/// Warm-ups stay under this share of what Claude Code's turns cost over the same days, on the limits it reports.
pub const WARM_SHARE: f64 = 0.02;
pub const WARM_SHARE_SPAN_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub fn warm_until_idle_ms(context_tokens: i64) -> i64 {
    if context_tokens < MIN_WARM_TOKENS {
        return 0;
    }
    let extra = if context_tokens >= LARGE_TOKENS { LARGE_EXTRA_MS } else { MEDIUM_EXTRA_MS };
    (CACHE_TTL_MS + extra).min(CEILING_MS)
}

fn has_source(state: &AppState) -> bool {
    state.usage.name() != "none"
}

/// How long an idle conversation may be kept warm: its size decides, within two hours on the limits Claude Code reports.
pub fn warm_window_ms(state: &AppState, context_tokens: i64) -> i64 {
    let by_size = warm_until_idle_ms(context_tokens);
    if has_source(state) { by_size } else { by_size.min(REPORTED_MAX_WINDOW_MS) }
}

/// The window promised in the cache view: none where no warm-up can happen. `ttl_ms` is a lifetime being reported right now.
pub fn allowed_window_ms(state: &AppState, running: &Running, context_tokens: i64, ttl_ms: Option<i64>, guards: bool) -> i64 {
    let known = has_source(state) || ttl_ms.is_some() || running.read(|s| s.cache_ttl_ms.is_some());
    if guards && known && crate::services::options::warming_on(state) && crate::services::workers::can(state, running, "warming") { warm_window_ms(state, context_tokens) } else { 0 }
}

/// True when this conversation would be kept warm if only its plan limits were known.
pub fn warm_unknown(state: &AppState, running: &Running, context_tokens: i64, ttl_ms: Option<i64>, now_ms: i64) -> bool {
    let ttl = ttl_ms.or_else(|| running.read(|s| s.cache_ttl_ms));
    crate::services::options::warming_on(state) && crate::services::workers::can(state, running, "warming") && warm_window_ms(state, context_tokens) > 0 && ttl.map_or(has_source(state), |t| t >= CACHE_TTL_MS) && limits_verdict(state, now_ms).is_none()
}

pub fn should_warm(context_tokens: i64, idle_ms: i64, since_last_call_ms: i64) -> bool {
    let limit = warm_until_idle_ms(context_tokens);
    limit > 0 && idle_ms < limit && since_last_call_ms >= WARM_EVERY_MS && since_last_call_ms < WARM_LATEST_MS
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdleAct {
    Keep,
    Summarize,
    /// The cache is already cold: the worker stops with nothing asked of the model.
    DropCold,
}

pub struct IdleInput {
    pub now_ms: i64,
    pub last_activity: i64,
    pub last_warm: i64,
    pub warm_ok_at: i64,
    pub expires_at: i64,
    pub ttl_ms: i64,
    pub quiet_ms: i64,
    /// How long this conversation may be kept warm while idle; 0 when its size or engine never is.
    pub window_ms: i64,
    pub may_warm: bool,
}

/// What to do now with a conversation, so that a summary is asked before the cache goes cold and never after.
pub fn idle_act(i: &IdleInput) -> IdleAct {
    let idle = i.now_ms - i.last_activity;
    let quiet = i.now_ms - i.last_activity.max(i.warm_ok_at);
    let act_from = i.expires_at - SUMMARY_MARGIN_MS;
    let expiring = i.ttl_ms >= CACHE_TTL_MS && act_from > i.last_activity && i.now_ms >= act_from && i.now_ms < i.expires_at;
    let window_over = i.window_ms > 0 && i.warm_ok_at > i.last_activity && idle >= i.window_ms;
    if quiet < i.quiet_ms && !expiring && !window_over {
        return IdleAct::Keep;
    }
    let warm_up_to_come = i.may_warm && idle < i.window_ms && i.now_ms - i.last_activity.max(i.last_warm) < WARM_LATEST_MS;
    if warm_up_to_come {
        IdleAct::Keep
    } else if i.now_ms >= i.expires_at {
        IdleAct::DropCold
    } else {
        IdleAct::Summarize
    }
}

/// Whether this conversation may be kept warm, timing apart: the warmer and the sweeper both ask here.
fn may_warm(state: &AppState, running: &Running, guards: bool, now: i64) -> bool {
    let sourced = has_source(state);
    guards && crate::services::options::warming_on(state) && crate::services::workers::can(state, running, "warming") && running.read(|s| s.session_id.is_some() && now < s.cache_expiry() && !s.warm_paused && !s.warm_failed_since_activity() && s.ttl_ms() >= CACHE_TTL_MS && (sourced || s.cache_ttl_ms.is_some()))
}

pub fn idle_act_of(state: &AppState, running: &Running, context_tokens: i64, guards: bool, now: i64) -> IdleAct {
    // Only an engine that can be warmed tells about its cache: no other loses a summary to a lifetime it never gave.
    let cached = crate::services::workers::can(state, running, "warming");
    let window_ms = if cached { warm_window_ms(state, context_tokens) } else { 0 };
    let may_warm = may_warm(state, running, guards, now);
    running.read(|s| {
        let (expires_at, ttl_ms) = if cached { (s.cache_expiry(), s.ttl_ms()) } else { (i64::MAX, 0) };
        idle_act(&IdleInput { now_ms: now, last_activity: s.last_activity, last_warm: s.last_warm, warm_ok_at: s.warm_ok_at, expires_at, ttl_ms, quiet_ms: state.config.idle_swap_secs * 1000, window_ms, may_warm })
    })
}

pub const RESUME_MAX_CONTEXT_PERCENT: f64 = 80.0;

pub struct ResumeInput {
    pub now_ms: i64,
    pub last_usage_ms: Option<i64>,
    pub last_warm_ok_ms: Option<i64>,
    pub context_tokens: Option<i64>,
    pub context_window: i64,
    pub has_resume_cap: bool,
    pub same_engine: bool,
    pub reset_after: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResumeChoice {
    Resume,
    Bootstrap,
}

pub fn resume_choice(i: ResumeInput) -> ResumeChoice {
    if !i.has_resume_cap || !i.same_engine || i.reset_after {
        return ResumeChoice::Bootstrap;
    }
    let Some(last) = i.last_usage_ms.into_iter().chain(i.last_warm_ok_ms).max() else { return ResumeChoice::Bootstrap };
    if i.now_ms >= last + CACHE_TTL_MS {
        return ResumeChoice::Bootstrap;
    }
    if let Some(tokens) = i.context_tokens
        && i.context_window > 0
        && tokens as f64 * 100.0 >= i.context_window as f64 * RESUME_MAX_CONTEXT_PERCENT
    {
        return ResumeChoice::Bootstrap;
    }
    ResumeChoice::Resume
}

/// Whether every window of a fresh limits document is under the guard; None when it is missing, old or unreadable.
fn under_guard(limits_json: &str, now_secs: i64) -> Option<bool> {
    let v = serde_json::from_str::<Value>(limits_json).ok()?;
    let updated = v.get("updated_at").and_then(Value::as_i64)?;
    if now_secs - updated > LIMITS_MAX_AGE_SECS {
        return None;
    }
    Some(["five_hour", "seven_day"].iter().all(|w| v.pointer(&format!("/{w}/used_percentage")).and_then(Value::as_f64).is_none_or(|p| p < GUARD_PERCENT)))
}

pub fn guards_allow(limits_json: &str, now_secs: i64) -> bool {
    under_guard(limits_json, now_secs) == Some(true)
}

pub struct CacheInputs {
    pub cache_warm: bool,
    pub expires_at: Option<i64>,
    pub warm_ok_at: i64,
    pub warm_failed: bool,
    pub paused: bool,
    pub window_ms: i64,
    pub last_activity: i64,
    pub ttl_ms: i64,
}

pub fn cache_view(i: &CacheInputs) -> (Option<i64>, Option<i64>) {
    let reported = if i.cache_warm { i.expires_at } else { None };
    let warmed = (i.warm_ok_at > 0).then_some(i.warm_ok_at + i.ttl_ms);
    let cache_until = match (reported, warmed) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let Some(until) = cache_until else { return (None, None) };
    if i.window_ms == 0 || i.ttl_ms < CACHE_TTL_MS || i.warm_failed || i.paused {
        return (cache_until, cache_until);
    }
    (cache_until, Some(until.max(i.last_activity + i.window_ms)))
}

pub fn apply_cache_view(s: &crate::services::workers::Status, meta: &mut crate::services::live::WorkerMeta, window_ms: i64) {
    let (cache_until, warm_until) = cache_view(&CacheInputs {
        cache_warm: meta.cache_warm,
        expires_at: meta.cache_expires_at,
        warm_ok_at: s.warm_ok_at,
        warm_failed: s.warm_failed_since_activity(),
        paused: s.warm_paused,
        window_ms,
        last_activity: s.last_activity,
        ttl_ms: s.ttl_ms(),
    });
    meta.cache_until = cache_until;
    meta.warm_until = warm_until;
}

/// Until Claude Code's first status line, the last model call read in the transcript stands for `prompt_cache`.
pub fn apply_estimate_cache(s: &crate::services::workers::Status, meta: &mut crate::services::live::WorkerMeta, window_ms: i64) {
    meta.cache_warm = s.last_usage > 0;
    meta.cache_expires_at = meta.cache_warm.then_some(s.last_usage + s.ttl_ms());
    apply_cache_view(s, meta, window_ms);
}

pub const LIMITS_EVERY_MS: i64 = 120_000;

pub fn limits_from_statusline(body: &Value, now_ms: i64) -> Option<Value> {
    let pool = body.get("pool")?;
    let pct = |w: &str| pool.pointer(&format!("/{w}/usedPct")).and_then(Value::as_f64);
    let (five, seven) = (pct("fiveHour"), pct("sevenDay"));
    if five.is_none() && seven.is_none() {
        return None;
    }
    Some(json!({"five_hour": {"used_percentage": five}, "seven_day": {"used_percentage": seven}, "updated_at": now_ms / 1000}))
}

async fn refresh_share(state: &AppState, now_ms: i64) {
    let from = now_ms - WARM_SHARE_SPAN_MS;
    let weigh = |(input, cache_write, cache_read, output)| token_weight(input, cache_write, cache_read, output);
    let within = match (q::turn_tokens_since(&state.pool, EngineKind::ClaudeCode.id(), from).await, q::warmup_tokens_since(&state.pool, from).await) {
        (Ok(turns), Ok(warmups)) => weigh(warmups) < weigh(turns) * WARM_SHARE,
        _ => false,
    };
    state.accounts.warm_within_share.store(within, Ordering::Relaxed);
}

async fn any_warmable(state: &AppState) -> bool {
    if !crate::services::options::warming_on(state) {
        return false;
    }
    for running in state.workers.all() {
        if crate::services::workers::can(state, &running, "warming") && running.read(|s| s.session_id.is_some()) && warm_window_ms(state, crate::services::live::context_tokens(state, &running).await) > 0 {
            return true;
        }
    }
    false
}

/// Reads what the guard decides on: the warming choice, then the source's limits or the share warm-ups have used.
pub async fn refresh_limits(state: &AppState, now_ms: i64) {
    crate::services::options::load(state).await;
    let source = state.usage.clone();
    if source.name() == "none" {
        if any_warmable(state).await {
            refresh_share(state, now_ms).await;
        }
        return;
    }
    let fresh = state.accounts.limits.lock().unwrap().as_ref().is_some_and(|(at, _)| now_ms - at < LIMITS_EVERY_MS);
    if fresh {
        return;
    }
    match source.limits(now_ms).await {
        Ok(limits) => *state.accounts.limits.lock().unwrap() = Some((now_ms, limits)),
        Err(why) => {
            if crate::util::net::offline(&state.config.net_dir) {
                state.accounts.offline_at.store(now_ms, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            let back = state.accounts.offline_at.load(std::sync::atomic::Ordering::Relaxed);
            let lost = now_ms - back > LIMITS_MAX_AGE_SECS * 1000 && state.accounts.limits.lock().unwrap().as_ref().is_none_or(|(at, _)| now_ms - at > LIMITS_MAX_AGE_SECS * 1000);
            if lost {
                let then = if source.limits_file_fallback() { "the warming guard falls back to the rate-limits file" } else { "no warm-up until they come back" };
                crate::services::bugs::report(state, crate::services::bugs::BugKind::LimitsUnavailable, None, &format!("{} gave no usage limits ({why}): {then}", source.name())).await;
            }
        }
    }
}

/// True while a turn cannot be answered through no fault of the agent: the laptop is offline, or every account behind the usage source waits for its reset.
pub fn no_service(state: &AppState, engine: &str, now_ms: i64) -> bool {
    let exhausted = || crate::util::sync::lock(&state.accounts.limits).as_ref().is_some_and(|(at, limits)| now_ms - at <= LIMITS_MAX_AGE_SECS * 1000 && limits.exhausted);
    crate::util::net::offline(&state.config.net_dir) || (state.engine.has(engine, "warming") && exhausted())
}

/// Whether the limits read in the last 15 minutes refuse; None without such a reading.
fn cached_refusal(state: &AppState, now_ms: i64) -> Option<bool> {
    crate::util::sync::lock(&state.accounts.limits).as_ref().filter(|(at, _)| now_ms - at <= LIMITS_MAX_AGE_SECS * 1000).map(|(_, limits)| limits.refuse.is_some())
}

/// Whether a turn nobody asked for may start: unlike warming, a missing or old limits file allows it, since that file is written only while a session runs.
pub fn wake_allowed(state: &AppState, engine: &str, now_ms: i64) -> bool {
    if no_service(state, engine, now_ms) {
        return false;
    }
    if !state.engine.has(engine, "warming") {
        return true;
    }
    if let Some(refused) = cached_refusal(state, now_ms) {
        return !refused;
    }
    if state.usage.limits_file_fallback() {
        return std::fs::read_to_string(&state.config.rate_limits_path).ok().and_then(|t| under_guard(&t, now_ms / 1000)) != Some(false);
    }
    state.usage.name() == "none"
}

/// Keeps the newest reading; `read_at` is the model call it came with, which a status line run again later does not move.
pub fn note_reported_limits(state: &AppState, limits: RateLimits, read_at: i64) {
    if limits.five_hour.is_none() && limits.seven_day.is_none() {
        return;
    }
    let mut kept = crate::util::sync::lock(&state.accounts.reported);
    if kept.is_none_or(|(at, _)| read_at >= at) {
        *kept = Some((read_at, limits));
    }
}

/// None when unknown: no reading, an old one, or no window of it still running.
fn reported_verdict(reading: Option<(i64, RateLimits)>, now_ms: i64) -> Option<bool> {
    let (_, limits) = reading.filter(|(at, _)| now_ms - at < REPORTED_MAX_AGE_MS)?;
    let mut used = [limits.five_hour, limits.seven_day].into_iter().flatten().filter(|w| w.resets_at.is_none_or(|r| r * 1000 > now_ms)).filter_map(|w| w.used_percentage).peekable();
    used.peek()?;
    Some(used.all(|p| p < REPORTED_GUARD_PERCENT))
}

/// Whether the plan limits allow a warm-up; None when they are unknown, which refuses.
fn limits_verdict(state: &AppState, now_ms: i64) -> Option<bool> {
    if !has_source(state) {
        return reported_verdict(*crate::util::sync::lock(&state.accounts.reported), now_ms);
    }
    if let Some(refused) = cached_refusal(state, now_ms) {
        return Some(!refused);
    }
    if !state.usage.limits_file_fallback() {
        return None;
    }
    std::fs::read_to_string(&state.config.rate_limits_path).ok().and_then(|t| under_guard(&t, now_ms / 1000))
}

pub fn guards_ok(state: &AppState, now_ms: i64) -> bool {
    limits_verdict(state, now_ms) == Some(true) && (has_source(state) || state.accounts.warm_within_share.load(Ordering::Relaxed))
}

/// `max_used` asks the plug-in to read the plan limits again and to send nothing unless they are under it.
pub async fn request_warm(dir: &Path, session: &str, id: i64, max_used: Option<f64>, wait: Duration) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let answer = dir.join(format!("{session}.answer"));
    let _ = std::fs::remove_file(&answer);
    let not_after = id / 1000 + wait.as_secs() as i64 + 30;
    let mut asked = json!({"id": id, "not_after": not_after});
    if let Some(max) = max_used {
        asked["max_used"] = max.into();
    }
    std::fs::write(dir.join(format!("{session}.request")), asked.to_string()).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    while started.elapsed() < wait {
        if let Ok(text) = std::fs::read_to_string(&answer)
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && v.get("id").and_then(Value::as_i64) == Some(id)
        {
            let _ = std::fs::remove_file(&answer);
            return Ok(v);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = std::fs::remove_file(dir.join(format!("{session}.request")));
    Err("no answer from the session".into())
}

async fn warm_one(state: &AppState, running: &Arc<Running>, session: &str, now: i64) -> ServiceResult<bool> {
    let thread = topics_q::get_thread(&state.pool, running.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let max_used = (!has_source(state)).then_some(REPORTED_GUARD_PERCENT);
    let result = request_warm(&state.config.warm_dir, session, now, max_used, Duration::from_secs(state.config.warm_wait_secs)).await;
    if let Ok(v) = &result
        && v.get("reason").and_then(Value::as_str) == Some("already warm")
        && let Some(until) = v.get("expires_at").and_then(Value::as_f64)
    {
        let warmed_at = (until as i64 - running.read(|s| s.ttl_ms())).min(now);
        running.apply(crate::services::workers::WorkerEvent::Warmed { ok: true }, warmed_at);
        crate::services::workers::refresh_cache_view(state, running, guards_ok(state, now)).await;
        return Ok(false);
    }
    let (ok, cache_read, input, output, reason) = match &result {
        Ok(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
            let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
            (true, n("cache_read"), n("input"), n("output"), None)
        }
        Ok(v) => (false, 0, 0, 0, Some(v.get("reason").and_then(Value::as_str).unwrap_or("not answered").to_string())),
        Err(e) => (false, 0, 0, 0, Some(e.clone())),
    };
    q::insert(&state.pool, &NewWarmup { thread_id: running.thread_id, topic_id: thread.topic_id, session_id: session, ts: now, ok, cache_read, input, output, reason: reason.as_deref() }).await?;
    if !has_source(state) {
        refresh_share(state, now).await;
    }
    {
        running.apply(crate::services::workers::WorkerEvent::Warmed { ok }, now);
    }
    crate::services::workers::refresh_cache_view(state, running, guards_ok(state, now)).await;
    Ok(ok)
}

pub async fn tick(state: &AppState, now: i64) -> usize {
    refresh_limits(state, now).await;
    let guards = guards_ok(state, now);
    for running in state.workers.all() {
        let paused = match topics_q::get_thread(&state.pool, running.thread_id).await {
            Ok(Some(thread)) => thread.state != "active" || crate::db::pending::count_open_for_thread(&state.pool, thread.id).await.unwrap_or(1) > 0,
            _ => true,
        };
        running.apply(crate::services::workers::WorkerEvent::WarmPaused(paused), now);
        crate::services::workers::refresh_cache_view(state, &running, guards).await;
    }
    if !guards {
        return 0;
    }
    let mut warmed = 0;
    for running in state.workers.all() {
        let (idle, since, session, blocked) = running.read(|s| {
            let since = now - s.last_activity.max(s.last_warm);
            (now - s.last_activity, since, s.session_id.clone(), s.working || s.stopping || !s.open_tools.is_empty())
        });
        let Some(session) = session else { continue };
        if blocked || !may_warm(state, &running, guards_ok(state, now), now) {
            continue;
        }
        let ctx = crate::services::live::context_tokens(state, &running).await;
        if !should_warm(ctx, idle, since) || idle >= warm_window_ms(state, ctx) {
            continue;
        }
        if warm_one(state, &running, &session, now).await.unwrap_or(false) {
            warmed += 1;
        }
    }
    warmed
}

pub async fn history(state: &AppState, thread_id: i64) -> ServiceResult<Vec<WarmupRow>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(q::for_thread(&state.pool, thread_id, 100).await?)
}

pub fn spawn_warmer(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            tick(&state, now_ms()).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_b_windows() {
        assert_eq!(warm_until_idle_ms(10_000), 0);
        assert_eq!(warm_until_idle_ms(49_999), 0);
        assert_eq!(warm_until_idle_ms(50_000), 2 * 3600 * 1000);
        assert_eq!(warm_until_idle_ms(199_999), 2 * 3600 * 1000);
        assert_eq!(warm_until_idle_ms(200_000), 5 * 3600 * 1000);
        assert!(warm_until_idle_ms(1_000_000) <= CEILING_MS);
    }

    #[test]
    fn warm_only_when_due_and_inside_window() {
        let h = 3600 * 1000;
        assert!(!should_warm(10_000, 2 * h, 2 * h));
        assert!(!should_warm(100_000, 30 * 60 * 1000, 30 * 60 * 1000));
        assert!(should_warm(100_000, 56 * 60 * 1000, 56 * 60 * 1000));
        assert!(!should_warm(100_000, 3 * h, 3 * h));
        assert!(should_warm(300_000, 3 * h, 56 * 60 * 1000));
        assert!(!should_warm(300_000, 6 * h, 6 * h));
    }

    #[test]
    fn never_warms_a_cache_that_may_have_expired() {
        let m = 60 * 1000;
        assert!(should_warm(300_000, 57 * m, 57 * m));
        assert!(!should_warm(300_000, 58 * m, 58 * m));
        assert!(!should_warm(300_000, 90 * m, 90 * m));
        assert!(!should_warm(300_000, 3 * 60 * m, 61 * m));
    }

    fn inputs() -> CacheInputs {
        CacheInputs { cache_warm: true, expires_at: Some(10 * 3600 * 1000), warm_ok_at: 0, warm_failed: false, paused: false, window_ms: 5 * 3600 * 1000, last_activity: 9 * 3600 * 1000, ttl_ms: CACHE_TTL_MS }
    }

    #[test]
    fn cache_view_plans_the_warm_window() {
        let h = 3600 * 1000;
        assert_eq!(cache_view(&inputs()), (Some(10 * h), Some(14 * h)));
        assert_eq!(cache_view(&CacheInputs { window_ms: 2 * h, ..inputs() }), (Some(10 * h), Some(11 * h)));
        assert_eq!(cache_view(&CacheInputs { window_ms: 0, ..inputs() }), (Some(10 * h), Some(10 * h)));
        assert_eq!(cache_view(&CacheInputs { warm_ok_at: 10 * h - 60_000, ..inputs() }), (Some(11 * h - 60_000), Some(14 * h)));
    }

    #[test]
    fn cache_view_promises_nothing_when_warming_stops() {
        let h = 3600 * 1000;
        for i in [CacheInputs { warm_failed: true, ..inputs() }, CacheInputs { paused: true, ..inputs() }, CacheInputs { window_ms: 0, ..inputs() }, CacheInputs { ttl_ms: 5 * 60 * 1000, ..inputs() }] {
            assert_eq!(cache_view(&i), (Some(10 * h), Some(10 * h)));
        }
        assert_eq!(cache_view(&CacheInputs { cache_warm: false, ..inputs() }), (None, None));
        assert_eq!(cache_view(&CacheInputs { expires_at: None, ..inputs() }), (None, None));
    }

    const M: i64 = 60 * 1000;
    const T0: i64 = 1000 * 60 * M;

    /// A large conversation whose last model call was at T0, looked at `after` minutes later.
    fn idle(after: i64) -> IdleInput {
        IdleInput { now_ms: T0 + after * M, last_activity: T0, last_warm: 0, warm_ok_at: 0, expires_at: T0 + 60 * M, ttl_ms: CACHE_TTL_MS, quiet_ms: 55 * M, window_ms: 120 * M, may_warm: false }
    }

    fn warmed(after: i64, at: i64) -> IdleInput {
        IdleInput { last_warm: T0 + at * M, warm_ok_at: T0 + at * M, expires_at: T0 + (at + 60) * M, may_warm: true, ..idle(after) }
    }

    #[test]
    fn a_conversation_that_is_not_warmed_is_summarized_five_minutes_before_its_cache_expires() {
        assert_eq!(idle_act(&idle(54)), IdleAct::Keep);
        assert_eq!(idle_act(&idle(55)), IdleAct::Summarize);
        assert_eq!(idle_act(&IdleInput { window_ms: 0, ..idle(55) }), IdleAct::Summarize);
        assert_eq!(idle_act(&IdleInput { quiet_ms: 600 * M, ..idle(55) }), IdleAct::Summarize, "a longer quiet time does not let the cache expire");
        assert_eq!(idle_act(&IdleInput { expires_at: T0 + 40 * M, ..idle(35) }), IdleAct::Summarize, "an earlier reported expiry wins");
    }

    #[test]
    fn a_planned_warm_up_keeps_the_conversation_until_the_window_ends() {
        let due = |after| IdleInput { may_warm: true, ..idle(after) };
        assert_eq!(idle_act(&due(55)), IdleAct::Keep);
        assert_eq!(idle_act(&due(57)), IdleAct::Keep);
        assert_eq!(idle_act(&due(58)), IdleAct::Summarize, "the warm-up did not come in time");
        assert_eq!(idle_act(&warmed(60, 55)), IdleAct::Keep);
        assert_eq!(idle_act(&warmed(111, 55)), IdleAct::Keep, "the next warm-up is due");
        assert_eq!(idle_act(&warmed(119, 110)), IdleAct::Keep);
        assert_eq!(idle_act(&warmed(120, 110)), IdleAct::Summarize, "the window is over");
    }

    #[test]
    fn a_warm_up_that_failed_or_is_no_longer_allowed_gives_a_summary_while_the_cache_is_warm() {
        let failed = IdleInput { last_warm: T0 + 55 * M, may_warm: false, ..idle(56) };
        assert_eq!(idle_act(&failed), IdleAct::Summarize);
        let lost = IdleInput { may_warm: false, ..warmed(80, 55) };
        assert_eq!(idle_act(&lost), IdleAct::Keep, "nothing is due before the next look");
        assert_eq!(idle_act(&IdleInput { may_warm: false, ..warmed(110, 55) }), IdleAct::Summarize);
    }

    #[test]
    fn a_cold_cache_is_never_summarized() {
        assert_eq!(idle_act(&idle(60)), IdleAct::DropCold);
        assert_eq!(idle_act(&IdleInput { may_warm: true, ..idle(300) }), IdleAct::DropCold, "the computer slept");
        assert_eq!(idle_act(&IdleInput { may_warm: true, ..warmed(400, 55) }), IdleAct::DropCold);
        let short = |after| IdleInput { ttl_ms: 5 * M, expires_at: T0 + 5 * M, ..idle(after) };
        assert_eq!(idle_act(&short(1)), IdleAct::Keep);
        assert_eq!(idle_act(&short(30)), IdleAct::Keep, "a cold cache alone stops nothing before the quiet time");
        assert_eq!(idle_act(&short(55)), IdleAct::DropCold);
    }

    #[test]
    fn statusline_pool_becomes_a_limits_document() {
        let body = json!({"pool": {"fiveHour": {"usedPct": 11}, "sevenDay": {"usedPct": 95.5}}});
        let doc = limits_from_statusline(&body, 1_000_000).unwrap();
        assert!(!guards_allow(&doc.to_string(), 1000));
        let low = limits_from_statusline(&json!({"pool": {"fiveHour": {"usedPct": 11}, "sevenDay": {"usedPct": 40}}}), 1_000_000).unwrap();
        assert!(guards_allow(&low.to_string(), 1000));
        assert!(limits_from_statusline(&json!({"pool": {"fiveHour": {"usedPct": null}}}), 1).is_none());
        assert!(limits_from_statusline(&json!({"error": "x"}), 1).is_none());
    }

    #[test]
    fn usage_guards() {
        let now = 1_000_000;
        assert!(guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":50}},"seven_day":{{"used_percentage":50}},"updated_at":{now}}}"#), now));
        assert!(!guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":91}},"seven_day":{{"used_percentage":10}},"updated_at":{now}}}"#), now));
        assert!(!guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":10}},"seven_day":{{"used_percentage":90}},"updated_at":{now}}}"#), now));
        assert!(!guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":10}},"updated_at":{}}}"#, now - 5000), now), "stale limits refuse");
        assert!(!guards_allow(r#"{"five_hour":{"used_percentage":10}}"#, now), "no date refuses");
        assert!(!guards_allow("not json", now));
    }

    fn reading(five: Option<f64>, seven: Option<f64>, resets_at: Option<i64>) -> RateLimits {
        let window = |p: Option<f64>| p.map(|p| crate::services::model::worker::RateWindow { used_percentage: Some(p), resets_at });
        RateLimits { five_hour: window(five), seven_day: window(seven) }
    }

    #[test]
    fn reported_limits_allow_only_when_known_recent_and_under_eighty() {
        let allows = |limits, age| reported_verdict(Some((T0, limits)), T0 + age * M) == Some(true);
        assert!(allows(reading(Some(79.9), Some(10.0), None), 0));
        assert!(!allows(reading(Some(80.0), Some(10.0), None), 0));
        assert!(!allows(reading(Some(10.0), Some(95.0), None), 0));
        assert!(allows(reading(Some(10.0), None, None), 0), "one window absent");
        assert!(allows(reading(None, Some(10.0), None), 0));
        assert!(!allows(reading(None, None, None), 0));
        assert_eq!(reported_verdict(None, T0), None);
        assert!(allows(reading(Some(10.0), Some(10.0), None), 59));
        assert!(!allows(reading(Some(10.0), Some(10.0), None), 60));
        let reset = |at_minute: i64| Some((T0 + at_minute * M) / 1000);
        assert!(allows(reading(Some(10.0), Some(10.0), reset(30)), 29));
        assert!(!allows(reading(Some(10.0), Some(10.0), reset(30)), 30), "every window reset since the reading");
        let mut mixed = reading(Some(99.0), Some(10.0), None);
        mixed.five_hour.as_mut().unwrap().resets_at = reset(30);
        assert!(!allows(mixed, 29));
        assert!(allows(mixed, 31), "a window that reset no longer counts");
    }

    fn resume_input() -> ResumeInput {
        ResumeInput { now_ms: 10_000_000, last_usage_ms: Some(9_000_000), last_warm_ok_ms: None, context_tokens: Some(100_000), context_window: 1_000_000, has_resume_cap: true, same_engine: true, reset_after: false }
    }

    #[test]
    fn resume_when_warm() {
        assert_eq!(resume_choice(resume_input()), ResumeChoice::Resume);
    }

    #[test]
    fn bootstrap_when_cold() {
        let i = ResumeInput { last_usage_ms: Some(10_000_000 - CACHE_TTL_MS), ..resume_input() };
        assert_eq!(resume_choice(i), ResumeChoice::Bootstrap);
    }

    #[test]
    fn bootstrap_without_resume_conditions() {
        assert_eq!(resume_choice(ResumeInput { has_resume_cap: false, ..resume_input() }), ResumeChoice::Bootstrap);
        assert_eq!(resume_choice(ResumeInput { same_engine: false, ..resume_input() }), ResumeChoice::Bootstrap);
        assert_eq!(resume_choice(ResumeInput { reset_after: true, ..resume_input() }), ResumeChoice::Bootstrap);
    }

    #[test]
    fn bootstrap_when_context_is_large() {
        assert_eq!(resume_choice(ResumeInput { context_tokens: Some(800_000), ..resume_input() }), ResumeChoice::Bootstrap);
        assert_eq!(resume_choice(ResumeInput { context_tokens: Some(799_999), ..resume_input() }), ResumeChoice::Resume);
    }

    #[test]
    fn warm_up_time_stands_in_for_missing_usage() {
        let i = ResumeInput { last_usage_ms: None, last_warm_ok_ms: Some(9_500_000), ..resume_input() };
        assert_eq!(resume_choice(i), ResumeChoice::Resume);
        let old = ResumeInput { last_usage_ms: Some(1_000_000), last_warm_ok_ms: Some(9_500_000), ..resume_input() };
        assert_eq!(resume_choice(old), ResumeChoice::Resume);
    }

    #[test]
    fn bootstrap_when_both_times_missing() {
        assert_eq!(resume_choice(ResumeInput { last_usage_ms: None, last_warm_ok_ms: None, ..resume_input() }), ResumeChoice::Bootstrap);
    }
}
