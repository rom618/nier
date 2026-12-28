use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WorkerMeta {
    pub model_id: String,
    pub model_name: String,
    pub effort: String,
    pub ctx_used: i64,
    pub ctx_size: i64,
    pub ctx_pct: Option<f64>,
    pub cache_warm: bool,
    pub cache_expires_at: Option<i64>,
    #[serde(default)]
    pub cache_until: Option<i64>,
    #[serde(default)]
    pub warm_until: Option<i64>,
    /// True when the conversation is not kept warm only because the plan limits are unknown.
    #[serde(default)]
    pub warm_unknown: bool,
    #[serde(default = "status_source")]
    pub source: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WorkerSnapshot {
    pub state: String,
    pub turn: bool,
    pub meta: WorkerMeta,
    pub hold: bool,
    pub bg: u32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct RateWindow {
    pub used_percentage: Option<f64>,
    pub resets_at: Option<i64>,
}

/// The plan limits Claude Code gives its status line, read when no usage source is set.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct RateLimits {
    pub five_hour: Option<RateWindow>,
    pub seven_day: Option<RateWindow>,
}

/// Tokens of one call weighted by their list price.
pub fn token_weight(input: i64, cache_write: i64, cache_read: i64, output: i64) -> f64 {
    input as f64 + cache_write as f64 * 1.19 + cache_read as f64 * 0.026 + output as f64 * 5.65
}

fn status_source() -> String {
    "status".into()
}
