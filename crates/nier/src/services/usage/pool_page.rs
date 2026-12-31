use crate::util::said::shown;
use crate::services::ccflare::{PoolDayTopic, PoolFamily, PoolStats, PoolTopicRow};
use crate::services::usage::{StatsDay, StatsDayTopic, StatsGroup, StatsModel, StatsOutside, StatsPage, StatsShared, StatsTopic};

fn group_label(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn stats_group(f: PoolFamily, week_start_ms: i64, topics: &[PoolTopicRow], day_topics: &[PoolDayTopic]) -> StatsGroup {
    let label = group_label(&f.name);
    let rows: Vec<&PoolTopicRow> = topics.iter().filter(|t| t.family == f.name).collect();
    let outside = StatsOutside {
        label: shown!("Outside Nier").into(),
        hint: shown!("This week's use that no topic holds: terminal sessions, other tools, scripts").into(),
        hint_said: None,
        pct: Some((f.week_pct - rows.iter().map(|t| t.account_pct).sum::<f64>()).max(0.0)),
        eur: Some((f.week_eur - rows.iter().map(|t| t.eur).sum::<f64>()).max(0.0)),
    };
    let days = f.days.iter().map(|d| StatsDay {
        ts: d.ts,
        pct: Some(d.account_pct),
        eur: Some(d.eur),
        topics: day_topics.iter().filter(|t| t.family == f.name && t.ts == d.ts).map(|t| StatsDayTopic { name: t.name.clone(), pct: Some(t.account_pct), eur: Some(t.eur), tokens: None, cache_read_tokens: None }).collect(),
        tokens: None,
        cache_read_tokens: None,
    });
    let topics = rows.iter().map(|t| StatsTopic {
        name: t.name.clone(),
        pct: Some(t.account_pct),
        eur: Some(t.eur),
        warm_eur: Some(t.warm_eur),
        conversations: Some(t.conversations),
        models: t.models.as_ref().map(|m| m.iter().map(|m| StatsModel { model: m.model.clone(), pct: Some(m.account_pct), eur: Some(m.eur), tokens: None, cache_read_tokens: None }).collect()),
        tokens: None,
        cache_read_tokens: None,
    });
    StatsGroup {
        key: f.name.clone(),
        currency: Some(shown!("€ excl. tax").into()),
        week_start_ms,
        week_pct: Some(f.week_pct),
        week_eur: Some(f.week_eur),
        today_pct: Some(f.today_pct),
        today_eur: Some(f.today_eur),
        total_pct: Some(f.week_pct),
        total_eur: Some(f.week_eur),
        warm_pct: None,
        warm_eur: None,
        days: days.collect(),
        topics: topics.collect(),
        outside: vec![outside],
        shared: Some(StatsShared { serving: f.serving, total: f.total, banked: f.banked, on_credits: f.on_credits, caps: f.caps, forecast: f.forecast, status: f.status, why: f.why }),
        accounts: Vec::new(),
        label,
        tokens: None,
        cache_read_tokens: None,
        about: None,
        warms: None,
    }
}

pub fn stats_page(pool: PoolStats) -> StatsPage {
    let groups = pool.families.into_iter().map(|f| stats_group(f, pool.week_start_ms, &pool.topics, &pool.day_topics)).collect();
    StatsPage { group_label: shown!("Engine family").into(), groups, pending: pool.pending }
}
