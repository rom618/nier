//! Stats and `/cost` without a usage service: the tokens of Nier's own records.

use crate::util::said::shown;
use crate::db::Pool;
use crate::db::warmups::{DayTokens, tokens_by_day};
use crate::engine::profile::{agy_base_model, usage_family};
use crate::error::ServiceResult;
use crate::services::ccflare::model_label;
use crate::services::stats::TOPIC_COST_DAYS;
use crate::services::usage::view::{engine_label, engine_rank};
use crate::services::usage::{StatsAccountUse, StatsDay, StatsDayTopic, StatsGroup, StatsModel, StatsPage, StatsTopic, StatsView, TopicCost};
use std::collections::BTreeMap;

const DAY_MS: i64 = 86_400_000;
const DAYS: i64 = 7;

#[derive(Clone, Copy, Default)]
struct Sum {
    tokens: i64,
    cache_read: i64,
}

impl Sum {
    fn add(&mut self, row: &DayTokens) {
        self.tokens += row.tokens;
        self.cache_read += row.cache_read;
    }
}

#[derive(Default)]
struct Engine {
    week: Sum,
    topics: BTreeMap<String, (Sum, BTreeMap<String, Sum>)>,
    days: BTreeMap<i64, (Sum, BTreeMap<String, Sum>)>,
}

fn model_of(row: &DayTokens) -> String {
    model_name(&row.engine, &row.model)
}

pub fn model_name(engine: &str, model: &str) -> String {
    let model = model.strip_prefix("plugin:").unwrap_or(model);
    let model = if usage_family(engine) == "antigravity" { agy_base_model(model) } else { model };
    if model.is_empty() { "unknown model".into() } else { model_label(model) }
}

fn by_tokens<T>(map: BTreeMap<String, T>, of: impl Fn(&T) -> i64) -> Vec<(String, T)> {
    let mut list: Vec<(String, T)> = map.into_iter().collect();
    list.sort_by_key(|(_, v)| std::cmp::Reverse(of(v)));
    list
}

/// `claude_reset` is the known end of Claude's 7-day window; without it a week is the 7 days shown.
pub async fn page(pool: &Pool, now_ms: i64, claude_reset: Option<i64>) -> ServiceResult<StatsView> {
    let midnights = crate::db::item_wake::local_midnights(pool, now_ms, DAYS).await?;
    let first = midnights.first().copied().unwrap_or(now_ms);
    let claude_week = claude_reset.map_or(first, |reset| reset - DAYS * DAY_MS);
    let rows = tokens_by_day(pool, first.min(claude_week), None, claude_week, first).await?;
    Ok(StatsView::Stats { page: build(&rows, &midnights, claude_week, claude_reset) })
}

fn build(rows: &[DayTokens], midnights: &[i64], claude_week: i64, claude_reset: Option<i64>) -> StatsPage {
    let mut engines: BTreeMap<(usize, &str), Engine> = BTreeMap::new();
    for row in rows {
        let key = usage_family(&row.engine);
        let engine = engines.entry((engine_rank(key), key)).or_default();
        if midnights.contains(&row.day) {
            let day = engine.days.entry(row.day).or_default();
            day.0.add(row);
            day.1.entry(row.topic.clone()).or_default().add(row);
        }
        if row.in_week {
            engine.week.add(row);
            let topic = engine.topics.entry(row.topic.clone()).or_default();
            topic.0.add(row);
            topic.1.entry(model_of(row)).or_default().add(row);
        }
    }
    let groups = engines.into_iter().map(|((_, key), engine)| group(key, engine, midnights, claude_week, claude_reset)).collect();
    StatsPage { group_label: shown!("Engine").into(), groups, pending: false }
}

fn group(key: &str, mut engine: Engine, midnights: &[i64], claude_week: i64, claude_reset: Option<i64>) -> StatsGroup {
    let reset = claude_reset.filter(|_| key == "claude");
    let days = midnights
        .iter()
        .map(|&ts| {
            let (sum, topics) = engine.days.remove(&ts).unwrap_or_default();
            let topics = by_tokens(topics, |s| s.tokens).into_iter().map(|(name, s)| StatsDayTopic { name, pct: None, eur: None, tokens: Some(s.tokens), cache_read_tokens: Some(s.cache_read) }).collect();
            StatsDay { ts, pct: None, eur: None, tokens: Some(sum.tokens), cache_read_tokens: Some(sum.cache_read), topics }
        })
        .collect();
    let topics = by_tokens(engine.topics, |(s, _)| s.tokens)
        .into_iter()
        .map(|(name, (s, models))| {
            let models = by_tokens(models, |s| s.tokens).into_iter().map(|(model, s)| StatsModel { model, pct: None, eur: None, tokens: Some(s.tokens), cache_read_tokens: Some(s.cache_read) }).collect();
            StatsTopic { name, pct: None, eur: None, tokens: Some(s.tokens), cache_read_tokens: Some(s.cache_read), warm_eur: None, conversations: None, models: Some(models) }
        })
        .collect();
    StatsGroup {
        key: key.into(),
        label: engine_label(key),
        currency: None,
        week_start_ms: if key == "claude" { claude_week } else { midnights.first().copied().unwrap_or(0) },
        week_pct: None,
        week_eur: None,
        today_pct: None,
        today_eur: None,
        total_pct: None,
        total_eur: None,
        warm_pct: None,
        warm_eur: None,
        tokens: Some(engine.week.tokens),
        cache_read_tokens: Some(engine.week.cache_read),
        days,
        topics,
        outside: Vec::new(),
        shared: None,
        accounts: reset.map(|reset| StatsAccountUse { label: None, week_pct: None, week_eur: None, week_resets_ms: Some(reset), plan: None }).into_iter().collect(),
        about: None,
        warms: None,
    }
}

pub async fn topic_cost(pool: &Pool, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost> {
    let since = now_ms - TOPIC_COST_DAYS * DAY_MS;
    let mut models: BTreeMap<String, i64> = BTreeMap::new();
    let mut cache_read = 0;
    for row in tokens_by_day(pool, since, Some(topic_id), since, since).await? {
        *models.entry(model_of(&row)).or_default() += row.tokens;
        cache_read += row.cache_read;
    }
    let by_model = by_tokens(models, |tokens| *tokens).into_iter().filter(|(_, tokens)| *tokens > 0).collect();
    Ok(TopicCost::Tokens { by_model, cache_read })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIDNIGHTS: [i64; 3] = [10 * DAY_MS, 11 * DAY_MS, 12 * DAY_MS];

    fn row(topic: &str, engine: &str, model: &str, day: i64, in_week: bool, tokens: i64, cache_read: i64) -> DayTokens {
        DayTokens { topic: topic.into(), engine: engine.into(), model: model.into(), day, in_week, tokens, cache_read }
    }

    #[test]
    fn tokens_are_grouped_by_the_engine_that_ran_then_by_topic_model_and_day() {
        let rows = [
            row("garden", "claude-code", "claude-opus-5-5", MIDNIGHTS[0], true, 100, 1000),
            row("garden", "claude-code", "claude-sonnet-5-6", MIDNIGHTS[2], true, 40, 0),
            row("atlas", "claude-code", "claude-opus-5-5", MIDNIGHTS[2], true, 200, 5),
            row("atlas", "agy", "claude-opus-5-5", MIDNIGHTS[1], true, 7, 0),
            row("garden", "pi", "", MIDNIGHTS[1], true, 3, 0),
            row("garden", "codex", "gpt-6-astra", MIDNIGHTS[1], true, 9, 2),
        ];
        let page = build(&rows, &MIDNIGHTS, MIDNIGHTS[0], None);
        assert_eq!(page.groups.iter().map(|g| (g.key.as_str(), g.tokens, g.cache_read_tokens)).collect::<Vec<_>>(), [("claude", Some(340), Some(1005)), ("codex", Some(9), Some(2)), ("antigravity", Some(7), Some(0)), ("pi", Some(3), Some(0))]);
        let claude = &page.groups[0];
        let topics: Vec<_> = claude.topics.iter().map(|t| (t.name.as_str(), t.tokens, t.models.as_ref().unwrap().iter().map(|m| (m.model.as_str(), m.tokens.unwrap())).collect::<Vec<_>>())).collect();
        assert_eq!(topics, [("atlas", Some(200), vec![("opus", 200)]), ("garden", Some(140), vec![("opus", 100), ("sonnet", 40)])]);
        let days: Vec<_> = claude.days.iter().map(|d| (d.tokens, d.topics.iter().map(|t| t.name.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(days, [(Some(100), vec!["garden"]), (Some(0), vec![]), (Some(240), vec!["atlas", "garden"])]);
        assert_eq!(page.groups[3].topics[0].models.as_ref().unwrap()[0].model, "unknown model");
        assert!(claude.accounts.is_empty() && claude.week_pct.is_none() && claude.currency.is_none() && claude.total_eur.is_none());
    }

    #[test]
    fn a_known_reset_gives_claude_alone_its_week() {
        let rows = [row("garden", "claude-code", "opus", MIDNIGHTS[0], false, 100, 0), row("garden", "claude-code", "opus", MIDNIGHTS[2], true, 40, 0), row("garden", "codex", "gpt-6-astra", MIDNIGHTS[0], true, 9, 0)];
        let page = build(&rows, &MIDNIGHTS, MIDNIGHTS[1], Some(MIDNIGHTS[1] + 7 * DAY_MS));
        let (claude, codex) = (&page.groups[0], &page.groups[1]);
        assert_eq!((claude.tokens, claude.days[0].tokens, claude.week_start_ms, claude.accounts[0].week_resets_ms), (Some(40), Some(100), MIDNIGHTS[1], Some(MIDNIGHTS[1] + 7 * DAY_MS)));
        assert_eq!((codex.tokens, codex.week_start_ms, codex.accounts.len()), (Some(9), MIDNIGHTS[0], 0));
    }
}
