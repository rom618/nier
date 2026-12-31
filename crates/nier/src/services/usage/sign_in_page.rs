//! Stats and `/cost` of a plain sign-in: the engine's own meter or cost figure, shared by topic.

use crate::util::said::{said, shown};
use crate::db::{Pool, engine_costs, limits, usage_slices};
use crate::engine::{EngineKind, list_prices};
use crate::error::ServiceResult;
use crate::services::usage::plan_price::{self, Rate};
use crate::services::usage::split::{Part, Slice, Split, Step, split};
use crate::services::usage::view::{engine_label, engine_rank};
use crate::services::usage::{AboutCost, StatsAbout, StatsAccountUse, StatsDay, StatsDayTopic, StatsGroup, StatsModel, StatsOutside, StatsTopic, StatsView, TopicCost, token_page};
use std::collections::BTreeMap;

const DAY_MS: i64 = 86_400_000;
const WEEK_MS: i64 = 7 * DAY_MS;
const SLOT_MS: i64 = 600_000;
/// Each metered engine, by its usage family and as a worker names it.
const METERED: [(&str, &str); 2] = [("claude", EngineKind::ClaudeCode.id()), (EngineKind::Codex.id(), EngineKind::Codex.id())];

/// A sum that is unknown as soon as one of its parts is.
type Known = Option<f64>;

fn add(sum: &mut Known, part: Known) {
    *sum = sum.zip(part).map(|(a, b)| a + b);
}

#[derive(Clone, Copy)]
struct Tally {
    pct: Known,
    warm: Known,
}

impl Default for Tally {
    fn default() -> Self {
        Self { pct: Some(0.0), warm: Some(0.0) }
    }
}

impl Tally {
    fn add(&mut self, part: &Part) {
        add(&mut self.pct, part.pct);
        add(&mut self.warm, part.warm_pct);
    }
}

/// The largest first, what has no figure last.
fn largest<T>(map: BTreeMap<String, T>, of: impl Fn(&T) -> Known) -> Vec<(String, T)> {
    let mut list: Vec<(String, T)> = map.into_iter().collect();
    list.sort_by(|a, b| of(&b.1).unwrap_or(-1.0).total_cmp(&of(&a.1).unwrap_or(-1.0)));
    list
}

async fn slices(pool: &Pool, key: &str, engine: &str, since: i64, now: i64, nier_only: bool) -> ServiceResult<Vec<Slice>> {
    let rows = usage_slices::since(pool, engine, since, nier_only).await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let weight = list_prices::weight(key, &r.model, r.input, r.cache_write, r.cache_read, r.output);
            // Work read late is not put before the rise it caused: its 10 minutes count at their end.
            let at = (r.slot + SLOT_MS).min(now);
            Slice { at, topic: r.topic, model: token_page::model_name(engine, &r.model), weight, warm: r.warm }
        })
        .collect())
}

/// One weekly window of an engine's meter, its rises shared.
struct Week {
    end: i64,
    used_pct: f64,
    split: Split,
}

/// The weeks that end after `since`, when one of them was read since then.
async fn weeks(pool: &Pool, key: &str, engine: &str, since: i64, now: i64) -> ServiceResult<Vec<Week>> {
    let rows = limits::since(pool, key, since).await?;
    if !rows.iter().any(|r| r.at >= since) {
        return Ok(Vec::new());
    }
    let first_end = rows.first().map_or(now, |r| r.window_end);
    let work = slices(pool, key, engine, first_end - WEEK_MS, now, false).await?;
    Ok(rows
        .chunk_by(|a, b| a.window_end == b.window_end)
        .map(|week| {
            let end = week[0].window_end;
            let steps: Vec<Step> = week.iter().map(|r| Step { at: r.at, used_pct: r.used_pct, base: r.base }).collect();
            Week { end, used_pct: steps.last().map_or(0.0, |s| s.used_pct), split: split(end - WEEK_MS, &steps, &work) }
        })
        .collect())
}

/// What is shown of one local day: from after `from` to `to` included.
fn within(at: i64, from: i64, to: i64) -> bool {
    at > from && at <= to
}

fn day_ends(midnights: &[i64], now: i64) -> impl Iterator<Item = (i64, i64)> {
    midnights.iter().enumerate().map(move |(i, &from)| (from, midnights.get(i + 1).copied().unwrap_or(now)))
}

fn days_of(weeks: &[Week], midnights: &[i64], first_start: i64, rate: Option<&Rate>, now: i64) -> Vec<StatsDay> {
    day_ends(midnights, now)
        .map(|(from, to)| {
            let (mut total, mut topics) = (0.0, BTreeMap::<String, Tally>::new());
            for week in weeks {
                for part in week.split.parts.iter().filter(|p| within(p.at, from, to)) {
                    total += part.pct.unwrap_or_default();
                    if let Some(topic) = &part.topic {
                        topics.entry(topic.clone()).or_default().add(part);
                    }
                }
                total += week.split.unsplit.iter().filter(|(at, _)| within(*at, from, to)).map(|(_, pct)| pct).sum::<f64>();
            }
            // A day before the first week ever read is unknown, never 0.
            let pct = (to > first_start).then_some(total);
            let topics = largest(topics, |t| t.pct).into_iter().map(|(name, t)| StatsDayTopic { name, pct: t.pct, eur: money(rate, t.pct), tokens: None, cache_read_tokens: None }).collect();
            StatsDay { ts: from, pct, eur: money(rate, pct), tokens: None, cache_read_tokens: None, topics }
        })
        .collect()
}

fn money(rate: Option<&Rate>, pct: Known) -> Known {
    Some(rate?.per_pct * pct?)
}

/// The group of an engine whose meter was read in the last 7 days.
async fn subscription(pool: &Pool, key: &str, engine: &str, midnights: &[i64], now: i64) -> ServiceResult<Option<StatsGroup>> {
    let weeks = weeks(pool, key, engine, now - WEEK_MS, now).await?;
    if weeks.is_empty() {
        return Ok(None);
    }
    let rate = plan_price::rate(pool, key, now).await?;
    let rate = rate.as_ref();
    let first_start = limits::first_start(pool, key).await?.unwrap_or(now);
    let running: Vec<&Week> = weeks.iter().filter(|w| w.end > now).collect();
    let mut topics: BTreeMap<String, (Tally, BTreeMap<String, Tally>)> = BTreeMap::new();
    let (mut all, mut outside, mut total) = (Tally::default(), None::<Tally>, 0.0);
    for week in &running {
        for part in &week.split.parts {
            all.add(part);
            total += part.pct.unwrap_or_default();
            match &part.topic {
                Some(name) => {
                    let topic = topics.entry(name.clone()).or_default();
                    topic.0.add(part);
                    topic.1.entry(part.model.clone()).or_default().add(part);
                }
                None => outside.get_or_insert_default().add(part),
            }
        }
        total += week.split.unsplit.iter().map(|(_, pct)| pct).sum::<f64>();
    }
    let total = (!running.is_empty()).then_some(total);
    let topics = largest(topics, |t| t.0.pct)
        .into_iter()
        .map(|(name, (t, models))| {
            let models = largest(models, |m| m.pct).into_iter().map(|(model, m)| StatsModel { model, pct: m.pct, eur: money(rate, m.pct), tokens: None, cache_read_tokens: None }).collect();
            StatsTopic { name, pct: t.pct, eur: money(rate, t.pct), tokens: None, cache_read_tokens: None, warm_eur: money(rate, t.warm), conversations: None, models: Some(models) }
        })
        .collect();
    let tool = if key == "claude" { "Claude Code" } else { "Codex" };
    let outside = outside.map(|t| {
        let hint = said!("{tool} sessions on this computer that no topic holds", tool = tool);
        StatsOutside { label: shown!("Outside Nier").into(), hint: hint.text.clone(), hint_said: Some(hint), pct: t.pct, eur: money(rate, t.pct) }
    });
    Ok(Some(StatsGroup {
        key: key.into(),
        label: engine_label(key),
        currency: rate.map(|r| r.currency.clone()),
        week_start_ms: running.iter().map(|w| w.end - WEEK_MS).min().unwrap_or(midnights[0]),
        week_pct: None,
        week_eur: None,
        today_pct: None,
        today_eur: None,
        total_pct: total,
        total_eur: money(rate, total),
        warm_pct: None,
        warm_eur: money(rate, total.and(all.warm)),
        tokens: None,
        cache_read_tokens: None,
        days: days_of(&weeks, midnights, first_start, rate, now),
        topics,
        outside: outside.into_iter().collect(),
        shared: None,
        accounts: running.iter().map(|w| StatsAccountUse { label: None, week_pct: Some(w.used_pct), week_eur: money(rate, Some(w.used_pct)), week_resets_ms: Some(w.end), plan: None }).collect(),
        about: Some(StatsAbout::Topics),
        warms: Some(false),
    }))
}

/// A topic's work by list-price weight: all of it, its warm-ups, and each model's part.
struct Weighed {
    all: Known,
    warm: Known,
    warmed: bool,
    models: BTreeMap<String, Known>,
}

impl Default for Weighed {
    fn default() -> Self {
        Self { all: Some(0.0), warm: Some(0.0), warmed: false, models: BTreeMap::new() }
    }
}

fn weighed(work: Vec<Slice>) -> BTreeMap<String, Weighed> {
    let mut topics: BTreeMap<String, Weighed> = BTreeMap::new();
    for slice in work {
        let Some(name) = slice.topic else { continue };
        let topic = topics.entry(name).or_default();
        add(&mut topic.all, slice.weight);
        if slice.warm {
            topic.warmed = true;
            add(&mut topic.warm, slice.weight);
        }
        add(topic.models.entry(slice.model).or_insert(Some(0.0)), slice.weight);
    }
    topics
}

/// The part `weight` of `usd` among a topic's `all`.
fn part_of(usd: f64, weight: Known, all: Known) -> Known {
    let (weight, all) = (weight?, all?);
    Some(if all > 0.0 { usd * weight / all } else { 0.0 })
}

fn priced_topic(name: String, usd: f64, work: Option<Weighed>) -> StatsTopic {
    let warm = match &work {
        Some(w) if w.warmed => part_of(usd, w.warm, w.all),
        _ => Some(0.0),
    };
    let models = work.filter(|w| !w.models.is_empty()).map(|w| {
        let all = w.all;
        largest(w.models, |m| *m).into_iter().map(|(model, weight)| StatsModel { model, pct: None, eur: part_of(usd, weight, all), tokens: None, cache_read_tokens: None }).collect()
    });
    StatsTopic { name, pct: None, eur: Some(usd), tokens: None, cache_read_tokens: None, warm_eur: warm, conversations: None, models }
}

/// Claude's group with an API key: money from its own cost figure, no limit share.
async fn paid_by_use(pool: &Pool, midnights: &[i64], now: i64) -> ServiceResult<Option<StatsGroup>> {
    let costs = engine_costs::since(pool, midnights[0]).await?;
    if costs.is_empty() {
        return Ok(None);
    }
    let first = engine_costs::first_slot(pool).await?.unwrap_or(now);
    let mut work = weighed(slices(pool, "claude", EngineKind::ClaudeCode.id(), midnights[0], now, true).await?);
    let mut topics: BTreeMap<String, f64> = BTreeMap::new();
    let days: Vec<StatsDay> = day_ends(midnights, now)
        .map(|(from, to)| {
            let mut of_day: BTreeMap<String, f64> = BTreeMap::new();
            for cost in costs.iter().filter(|c| c.slot >= from && c.slot < to) {
                *of_day.entry(cost.topic.clone()).or_default() += cost.usd;
                *topics.entry(cost.topic.clone()).or_default() += cost.usd;
            }
            let eur = (to > first).then(|| of_day.values().sum());
            let of_day = largest(of_day, |usd| Some(*usd)).into_iter().map(|(name, usd)| StatsDayTopic { name, pct: None, eur: Some(usd), tokens: None, cache_read_tokens: None }).collect();
            StatsDay { ts: from, pct: None, eur, tokens: None, cache_read_tokens: None, topics: of_day }
        })
        .collect();
    let week: f64 = topics.values().sum();
    let today = days.last().and_then(|d| d.eur);
    let topics: Vec<StatsTopic> = largest(topics, |usd| Some(*usd)).into_iter().map(|(name, usd)| { let of = work.remove(&name); priced_topic(name, usd, of) }).collect();
    let mut warm = Some(0.0);
    topics.iter().for_each(|t| add(&mut warm, t.warm_eur));
    Ok(Some(StatsGroup {
        key: "claude".into(),
        label: engine_label("claude"),
        currency: Some("$".into()),
        week_start_ms: midnights[0],
        week_pct: None,
        week_eur: Some(week),
        today_pct: None,
        today_eur: today,
        total_pct: None,
        total_eur: Some(week),
        warm_pct: None,
        warm_eur: warm,
        tokens: None,
        cache_read_tokens: None,
        days,
        topics,
        outside: Vec::new(),
        shared: None,
        accounts: Vec::new(),
        about: Some(StatsAbout::Money),
        warms: Some(false),
    }))
}

/// The token page, where each engine with a meter or a cost figure of its own takes its place.
pub async fn page(pool: &Pool, now: i64, claude_reset: Option<i64>) -> ServiceResult<StatsView> {
    let StatsView::Stats { mut page } = token_page::page(pool, now, claude_reset).await?;
    let midnights = crate::db::item_wake::local_midnights(pool, now, 7).await?;
    for (key, engine) in METERED {
        let group = match subscription(pool, key, engine, &midnights, now).await? {
            None if key == "claude" => paid_by_use(pool, &midnights, now).await?,
            group => group,
        };
        if let Some(group) = group {
            page.groups.retain(|g| g.key != key);
            page.groups.push(group);
        }
    }
    page.groups.sort_by_key(|g| engine_rank(&g.key));
    Ok(StatsView::Stats { page })
}

pub async fn topic_cost(pool: &Pool, topic_id: i64, now: i64) -> ServiceResult<TopicCost> {
    let since = now - crate::services::stats::TOPIC_COST_DAYS * DAY_MS;
    let Some(topic) = crate::db::topics::get_topic(pool, topic_id).await? else { return token_page::topic_cost(pool, topic_id, now).await };
    let (mut costs, mut from) = (Vec::new(), now);
    for (key, engine) in METERED {
        let weeks = weeks(pool, key, engine, since, now).await?;
        let mut pct: Option<Known> = None;
        for part in weeks.iter().flat_map(|w| &w.split.parts).filter(|p| p.at > since && p.topic.as_deref() == Some(&topic.name)) {
            add(pct.get_or_insert(Some(0.0)), part.pct);
        }
        if let Some(pct) = pct {
            let rate = plan_price::rate(pool, key, now).await?;
            let money = money(rate.as_ref(), pct).zip(rate).map(|(amount, rate)| (amount, rate.currency));
            costs.push(AboutCost::Share { engine: engine_label(key), pct, money });
            from = from.min(limits::first_start(pool, key).await?.unwrap_or(now).max(since));
        } else if key == "claude" {
            let paid: Vec<f64> = engine_costs::since(pool, since).await?.into_iter().filter(|c| c.topic == topic.name).map(|c| c.usd).collect();
            if !paid.is_empty() {
                costs.push(AboutCost::Money { usd: paid.iter().sum() });
                from = from.min(engine_costs::first_slot(pool).await?.unwrap_or(now).max(since));
            }
        }
    }
    if costs.is_empty() {
        return token_page::topic_cost(pool, topic_id, now).await;
    }
    // The days the figures really cover, when they start less than 35 days ago.
    let days = (now - from + DAY_MS - 1) / DAY_MS;
    Ok(TopicCost::About { costs, days: days.max(1) })
}
