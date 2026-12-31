use crate::util::said::shown;
use crate::services::usage::day_points::Points;
use crate::services::usage::{StatsAccountUse, StatsDay, StatsDayTopic, StatsGroup, StatsModel, StatsOutside, StatsPlan, StatsTopic};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];

#[derive(Default)]
pub struct TopicPoints {
    pub name: String,
    pub points: f64,
    pub models: [f64; 3],
    pub warm_points: f64,
}

/// One ledger account and its topics; without `ledger`, the topics of every session when no account is known.
pub struct AccountInput<'a> {
    pub ledger: Option<&'a Value>,
    pub rows: Vec<TopicPoints>,
    pub elsewhere: Option<f64>,
}

pub struct DayUsage {
    pub midnights: Vec<i64>,
    pub sessions: Vec<HashMap<String, Points>>,
    pub topic_of_session: HashMap<String, String>,
}

struct Merged {
    pct: f64,
    eur: Option<f64>,
    warm_eur: Option<f64>,
    models: [(f64, Option<f64>); 3],
}

impl Default for Merged {
    fn default() -> Self {
        Self { pct: 0.0, eur: Some(0.0), warm_eur: Some(0.0), models: [(0.0, Some(0.0)); 3] }
    }
}

#[derive(Default)]
struct Outside {
    held: Vec<(Option<f64>, Option<f64>)>,
    elsewhere: Vec<(Option<f64>, Option<f64>)>,
    all: Vec<(Option<f64>, Option<f64>)>,
}

fn number(a: &Value, path: &str) -> Option<f64> {
    a.pointer(path).and_then(Value::as_f64)
}

fn name_of(a: &Value) -> Option<String> {
    a.get("account").and_then(Value::as_str).map(str::to_string)
}

fn capacity(a: &Value) -> Option<f64> {
    number(a, "/month/days").filter(|d| *d > 0.0).map(|d| (100.0 * d) / 7.0)
}

fn rate(a: &Value) -> Option<f64> {
    Some(number(a, "/billing/priceEur")? / capacity(a)?)
}

fn times(x: Option<f64>, rate: Option<f64>) -> Option<f64> {
    Some(x? * rate?)
}

fn add(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(a? + b?)
}

fn total(list: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    list.into_iter().try_fold(0.0, |s, x| Some(s + x?))
}

fn plan(a: &Value) -> Option<StatsPlan> {
    let month = a.get("month")?;
    let (capacity, rate) = (capacity(a), rate(a));
    let bonus = number(a, "/month/bonusPoints");
    let unused = number(a, "/month/unusedPoints");
    let used = capacity.zip(bonus).zip(unused).map(|((c, b), u)| c + b - u);
    Some(StatsPlan {
        month_label: month.get("key").and_then(Value::as_str).map(str::to_string),
        month_end_ms: number(a, "/month/end").map(|e| e as i64),
        month_used: number(a, "/month/usedPoints"),
        capacity,
        bonus,
        unused,
        price_eur: number(a, "/billing/priceEur"),
        rate,
        used,
        used_eur: times(used, rate),
        net_eur: times(bonus.zip(unused).map(|(b, u)| b - u), rate),
    })
}

fn account_use(a: &Value) -> StatsAccountUse {
    let week = number(a, "/runningWindow/usedPct");
    StatsAccountUse {
        label: name_of(a),
        week_pct: week,
        week_eur: times(week, rate(a)),
        week_resets_ms: number(a, "/runningWindow/resetAt").map(|r| r as i64).filter(|r| *r > 0),
        plan: plan(a),
    }
}

fn merge(topics: &mut BTreeMap<String, Merged>, input: &AccountInput) {
    let rate = input.ledger.and_then(rate);
    for t in &input.rows {
        let m = topics.entry(t.name.clone()).or_default();
        m.pct += t.points;
        m.eur = add(m.eur, times(Some(t.points), rate));
        m.warm_eur = add(m.warm_eur, times(Some(t.warm_points), rate));
        for ((pct, eur), p) in m.models.iter_mut().zip(t.models) {
            if p > 0.0 {
                *pct += p;
                *eur = add(*eur, times(Some(p), rate));
            }
        }
    }
}

fn topic_list(topics: BTreeMap<String, Merged>) -> Vec<StatsTopic> {
    let mut list: Vec<StatsTopic> = topics
        .into_iter()
        .map(|(name, m)| StatsTopic {
            name,
            pct: Some(m.pct),
            eur: m.eur,
            warm_eur: m.warm_eur,
            conversations: None,
            models: Some(MODELS.iter().zip(m.models).filter(|(_, (p, _))| *p > 0.0).map(|(model, (p, eur))| StatsModel { model: (*model).into(), pct: Some(p), eur, tokens: None, cache_read_tokens: None }).collect()),
            tokens: None,
            cache_read_tokens: None,
        })
        .collect();
    list.sort_by(|x, y| y.pct.partial_cmp(&x.pct).unwrap_or(std::cmp::Ordering::Equal));
    list
}

fn outside_of(inputs: &[AccountInput]) -> Outside {
    let mut out = Outside::default();
    for input in inputs {
        let Some(a) = input.ledger else { continue };
        let rate = rate(a);
        let nier: f64 = input.rows.iter().map(|t| t.points).sum();
        let outside = number(a, "/runningWindow/usedPct").map(|week| (week - nier).max(0.0));
        let other = outside.zip(input.elsewhere).map(|(o, e)| e.min(o));
        let held = outside.zip(other).map(|(o, e)| (o - e).max(0.0));
        out.held.push((held, times(held, rate)));
        out.elsewhere.push((other, times(other, rate)));
        out.all.push((outside, times(outside, rate)));
    }
    out
}

fn outside_row(label: &str, hint: &str, list: &[(Option<f64>, Option<f64>)]) -> StatsOutside {
    StatsOutside { label: label.into(), hint: hint.into(), hint_said: None, pct: total(list.iter().map(|x| x.0)), eur: total(list.iter().map(|x| x.1)) }
}

fn days_of(usage: &DayUsage, inputs: &[AccountInput]) -> Vec<StatsDay> {
    let rates: HashMap<String, Option<f64>> = inputs.iter().filter_map(|i| i.ledger).filter_map(|a| Some((name_of(a)?, rate(a)))).collect();
    let any = inputs.iter().all(|i| i.ledger.is_none());
    let days = usage.midnights.iter().zip(&usage.sessions);
    days.map(|(ts, sessions)| {
        let mut by_topic: BTreeMap<&String, (f64, Option<f64>)> = BTreeMap::new();
        for (id, points) in sessions {
            let Some(topic) = usage.topic_of_session.get(id) else { continue };
            for (account, p) in points.iter().filter(|(account, p)| **p > 0.0 && (any || rates.contains_key(*account))) {
                let x = by_topic.entry(topic).or_insert((0.0, Some(0.0)));
                x.0 += p;
                x.1 = add(x.1, times(Some(*p), rates.get(account).copied().flatten()));
            }
        }
        let topics = by_topic.into_iter().map(|(name, (pct, eur))| StatsDayTopic { name: name.clone(), pct: Some(pct), eur, tokens: None, cache_read_tokens: None }).collect();
        StatsDay { ts: *ts, pct: None, eur: None, topics, tokens: None, cache_read_tokens: None }
    })
    .collect()
}

/// The Claude tab: any number of accounts, their topics and days added, their limits kept apart.
pub fn claude_group(inputs: Vec<AccountInput>, week_start_ms: i64, days: Option<&DayUsage>) -> StatsGroup {
    let accounts: Vec<StatsAccountUse> = inputs.iter().filter_map(|i| i.ledger).map(account_use).collect();
    let mut merged = BTreeMap::new();
    for input in &inputs {
        merge(&mut merged, input);
    }
    let outside = outside_of(&inputs);
    let topics = topic_list(merged);
    let known = !accounts.is_empty() || !topics.is_empty();
    let rows: Vec<&TopicPoints> = inputs.iter().flat_map(|i| &i.rows).collect();
    let nier_pct: f64 = rows.iter().map(|t| t.points).sum();
    let nier_eur = total(topics.iter().map(|t| t.eur));
    StatsGroup {
        key: "claude".into(),
        label: "Claude".into(),
        currency: Some("EUR".into()),
        week_start_ms,
        week_pct: None,
        week_eur: None,
        today_pct: None,
        today_eur: None,
        total_pct: total(outside.all.iter().map(|x| x.0)).filter(|_| known).map(|o| nier_pct + o),
        total_eur: add(nier_eur, total(outside.all.iter().map(|x| x.1))).filter(|_| known),
        warm_pct: known.then(|| rows.iter().map(|t| t.warm_points).sum()),
        warm_eur: total(topics.iter().map(|t| t.warm_eur)).filter(|_| known),
        days: days.map_or_else(Vec::new, |d| days_of(d, &inputs)),
        outside: if accounts.is_empty() {
            Vec::new()
        } else {
            vec![
                outside_row(shown!("Claude Code outside Nier"), shown!("Claude Code and other agents that no topic holds: terminal sessions, pi, scripts"), &outside.held),
                outside_row(shown!("Not Claude Code"), shown!("Use that did not go through the shared pool: claude.ai, the phone and desktop apps"), &outside.elsewhere),
            ]
        },
        topics,
        shared: None,
        accounts,
        tokens: None,
        cache_read_tokens: None,
        about: None,
        warms: None,
    }
}
