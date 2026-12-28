use crate::services::usage::JsonApi;
use crate::util::sync::lock;
use serde_json::Value;
use std::collections::HashMap;

pub const DAYS: usize = 7;
const PAST_TTL_MS: i64 = 3_600_000;
const TODAY_TTL_MS: i64 = 60_000;
const PARALLEL_CALLS: usize = 4;
const IDS_PER_CALL: usize = 200;

pub type Points = HashMap<String, f64>;

pub struct DayCache {
    rows: std::sync::Mutex<HashMap<(i64, String), (i64, Points)>>,
    gate: tokio::sync::Semaphore,
}

impl Default for DayCache {
    fn default() -> Self {
        Self { rows: Default::default(), gate: tokio::sync::Semaphore::new(PARALLEL_CALLS) }
    }
}

fn account_points(s: &Value) -> Points {
    let points = |v: &Value| v.get("points").and_then(Value::as_f64).unwrap_or(0.0);
    if let Some(list) = s.get("byAccount").and_then(Value::as_array) {
        return list.iter().filter_map(|a| Some((a.get("account")?.as_str()?.to_string(), points(a)))).collect();
    }
    s.pointer("/accounts/0").and_then(Value::as_str).map(|a| (a.to_string(), points(s))).into_iter().collect()
}

impl DayCache {
    async fn since(&self, api: &dyn JsonApi, from: i64, ids: &[String]) -> Result<HashMap<String, Points>, String> {
        let _slot = self.gate.acquire().await.map_err(|e| e.to_string())?;
        let body = api.get(&format!("/api/agent/usage/sessions?ids={}&from={from}", ids.join(","))).await?;
        let sessions = body.get("sessions").and_then(Value::as_array).into_iter().flatten();
        Ok(sessions.filter_map(|s| Some((s.get("sessionId")?.as_str()?.to_string(), account_points(s)))).collect())
    }

    /// Per local day (oldest first, the last one is today), each session's points per account: usage since that midnight minus usage since the next one.
    pub async fn read(&self, api: &dyn JsonApi, ids: &[String], midnights: &[i64], now: i64) -> Result<Vec<HashMap<String, Points>>, String> {
        let stale: Vec<Vec<String>> = {
            let rows = lock(&self.rows);
            midnights.iter().enumerate().map(|(i, ts)| {
                let ttl = if i + 1 == midnights.len() { TODAY_TTL_MS } else { PAST_TTL_MS };
                ids.iter().filter(|id| rows.get(&(*ts, (*id).clone())).is_none_or(|(at, _)| now - at >= ttl)).cloned().collect()
            }).collect()
        };
        let mut calls = Vec::new();
        for (i, ts) in midnights.iter().enumerate() {
            let mut wanted = stale[i].clone();
            if i > 0 {
                wanted.extend(stale[i - 1].iter().cloned());
            }
            wanted.sort();
            wanted.dedup();
            calls.extend(wanted.chunks(IDS_PER_CALL).map(|c| (i, *ts, c.to_vec())));
        }
        let answers = futures_util::future::join_all(calls.iter().map(|(_, ts, chunk)| self.since(api, *ts, chunk))).await;
        let mut since: Vec<HashMap<String, Points>> = vec![HashMap::new(); midnights.len()];
        for ((i, _, _), answer) in calls.iter().zip(answers) {
            since[*i].extend(answer?);
        }
        let mut rows = lock(&self.rows);
        for (i, ts) in midnights.iter().enumerate() {
            for id in &stale[i] {
                let mut day = since[i].get(id).cloned().unwrap_or_default();
                if let Some(later) = since.get(i + 1).and_then(|s| s.get(id)) {
                    for (account, points) in &mut day {
                        *points = (*points - later.get(account).copied().unwrap_or(0.0)).max(0.0);
                    }
                }
                rows.insert((*ts, id.clone()), (now, day));
            }
        }
        rows.retain(|(ts, _), _| midnights.first().is_none_or(|first| ts >= first));
        Ok(midnights.iter().map(|ts| ids.iter().filter_map(|id| rows.get(&(*ts, id.clone())).map(|(_, p)| (id.clone(), p.clone()))).collect()).collect())
    }
}
