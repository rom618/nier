pub mod account_page;
pub mod ccflare;
pub mod claude_limits;
pub mod codex_limits;
pub mod day_points;
pub mod engine_cost;
pub mod plan_price;
pub mod pool_page;
pub mod router;
pub mod sign_in;
pub mod sign_in_page;
pub mod split;
pub mod stats;
pub mod token_page;
pub mod view;

pub use view::{AccountState, AccountUsage, EngineUsage, LeftStatus, LimitWindow, UsageFrom, UsageView};

use crate::util::said::Said;
use crate::AppState;
use crate::config::{Config, KeySource, UsageConfig};
use crate::error::ServiceResult;
use crate::services::ccflare::{Ccflare, PoolCap, PoolForecast, PoolStatus};
use crate::services::stats::{Meter, ThreadAccount};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use utoipa::ToSchema;

#[async_trait]
pub trait JsonApi: Send + Sync {
    async fn get(&self, path_and_query: &str) -> Result<Value, String>;
}

pub const KEY_COMMAND_TTL: std::time::Duration = std::time::Duration::from_secs(600);
const KEY_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

pub struct HttpJson {
    name: &'static str,
    base: String,
    key: KeySource,
    key_ttl: std::time::Duration,
    cached: tokio::sync::Mutex<Option<(std::time::Instant, String)>>,
    client: reqwest::Client,
}

impl HttpJson {
    pub fn new(name: &'static str, base: &str, key: KeySource) -> Self {
        Self { name, base: base.trim_end_matches('/').to_string(), key, key_ttl: KEY_COMMAND_TTL, cached: tokio::sync::Mutex::new(None), client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().expect("http client") }
    }

    pub fn with_key_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.key_ttl = ttl;
        self
    }

    async fn key(&self, renew: bool) -> Result<String, String> {
        match &self.key {
            KeySource::File { path, private } => {
                if *private && !key_is_private(path) {
                    return Err(format!("the {} key file {} is missing or readable by others (chmod 600)", self.name, path.display()));
                }
                std::fs::read_to_string(path).map(|k| k.trim().to_string()).map_err(|_| format!("no {} key", self.name))
            }
            KeySource::Command(argv) => {
                let mut cached = self.cached.lock().await;
                if !renew && let Some((at, key)) = cached.as_ref() && at.elapsed() < self.key_ttl {
                    return Ok(key.clone());
                }
                *cached = None;
                let key = run_key_command(self.name, argv).await?;
                *cached = Some((std::time::Instant::now(), key.clone()));
                Ok(key)
            }
        }
    }

    async fn send(&self, path_and_query: &str, key: &str) -> Result<reqwest::Response, String> {
        self.client.get(format!("{}{path_and_query}", self.base)).bearer_auth(key).send().await.map_err(|e| describe(&e))
    }
}

fn describe(e: &reqwest::Error) -> String {
    let kind = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "connect"
    } else if e.is_decode() {
        "decode"
    } else if e.is_body() {
        "body"
    } else {
        "request"
    };
    let mut text = format!("{e} ({kind})");
    let mut cause = std::error::Error::source(e);
    while let Some(c) = cause {
        text.push_str(&format!(": {c}"));
        cause = c.source();
    }
    text
}

async fn run_key_command(name: &str, argv: &[String]) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or_else(|| format!("the {name} key command is empty"))?;
    let child = tokio::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(KEY_COMMAND_TIMEOUT, child).await.map_err(|_| format!("the {name} key command `{program}` took over {} s", KEY_COMMAND_TIMEOUT.as_secs()))?.map_err(|e| format!("the {name} key command `{program}` did not start: {e}"))?;
    let key = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || key.is_empty() {
        return Err(format!("the {name} key command `{program}` gave no key ({})", out.status));
    }
    Ok(key)
}

pub fn key_is_private(path: &std::path::Path) -> bool {
    crate::platform::files::is_private(path).is_ok_and(|private| private)
}

#[async_trait]
impl JsonApi for HttpJson {
    async fn get(&self, path_and_query: &str) -> Result<Value, String> {
        let mut res = self.send(path_and_query, &self.key(false).await?).await?;
        if res.status() == reqwest::StatusCode::UNAUTHORIZED && matches!(self.key, KeySource::Command(_)) {
            res = self.send(path_and_query, &self.key(true).await?).await?;
        }
        if !res.status().is_success() {
            return Err(format!("{} answered {}", self.name, res.status()));
        }
        res.json().await.map_err(|e| describe(&e))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub refuse: Option<String>,
    pub exhausted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TopicCost {
    Points(f64),
    Share { account_pct: f64, eur: f64 },
    Tokens { by_model: Vec<(String, i64)>, cache_read: i64 },
    /// What a plain sign-in can tell of a topic, over the days its figures really cover.
    About { costs: Vec<AboutCost>, days: i64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum AboutCost {
    /// Part of one account's weekly limit, None when a model it ran has no listed price; money with its currency once a plan price is typed.
    Share { engine: String, pct: Option<f64>, money: Option<(f64, String)> },
    /// The engine's own cost figure, for an API key.
    Money { usd: f64 },
}

#[derive(Clone, Debug, Serialize, ToSchema)]
#[serde(tag = "model", rename_all = "lowercase")]
pub enum StatsView {
    Stats { page: StatsPage },
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsPage {
    pub group_label: String,
    pub groups: Vec<StatsGroup>,
    pub pending: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsGroup {
    pub key: String,
    pub label: String,
    pub currency: Option<String>,
    pub week_start_ms: i64,
    pub week_pct: Option<f64>,
    pub week_eur: Option<f64>,
    pub today_pct: Option<f64>,
    pub today_eur: Option<f64>,
    pub total_pct: Option<f64>,
    pub total_eur: Option<f64>,
    pub warm_pct: Option<f64>,
    pub warm_eur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<i64>,
    pub days: Vec<StatsDay>,
    pub topics: Vec<StatsTopic>,
    pub outside: Vec<StatsOutside>,
    pub shared: Option<StatsShared>,
    pub accounts: Vec<StatsAccountUse>,
    /// What of a plain sign-in's figures is an estimate; absent with a usage service.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<StatsAbout>,
    /// False when Nier keeps nothing warm with this sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warms: Option<bool>,
}

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StatsAbout {
    /// The totals are the engine's; the split per topic is an estimate.
    Topics,
    /// Every amount is an estimate, and there is no limit.
    Money,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsAccountUse {
    pub label: Option<String>,
    pub week_pct: Option<f64>,
    pub week_eur: Option<f64>,
    pub week_resets_ms: Option<i64>,
    pub plan: Option<StatsPlan>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsDay {
    pub ts: i64,
    pub pct: Option<f64>,
    pub eur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<i64>,
    pub topics: Vec<StatsDayTopic>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsDayTopic {
    pub name: String,
    pub pct: Option<f64>,
    pub eur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsTopic {
    pub name: String,
    pub pct: Option<f64>,
    pub eur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<i64>,
    pub warm_eur: Option<f64>,
    pub conversations: Option<i64>,
    pub models: Option<Vec<StatsModel>>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsModel {
    pub model: String,
    pub pct: Option<f64>,
    pub eur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsOutside {
    pub label: String,
    pub hint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint_said: Option<Said>,
    pub pct: Option<f64>,
    pub eur: Option<f64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsShared {
    pub serving: i64,
    pub total: i64,
    pub banked: i64,
    pub on_credits: i64,
    pub caps: Vec<PoolCap>,
    pub forecast: Option<PoolForecast>,
    pub status: PoolStatus,
    pub why: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct StatsPlan {
    pub month_label: Option<String>,
    pub month_end_ms: Option<i64>,
    pub month_used: Option<f64>,
    pub capacity: Option<f64>,
    pub bonus: Option<f64>,
    pub unused: Option<f64>,
    pub price_eur: Option<f64>,
    pub rate: Option<f64>,
    pub used: Option<f64>,
    pub used_eur: Option<f64>,
    pub net_eur: Option<f64>,
}

#[async_trait]
pub trait UsageSource: Send + Sync {
    fn name(&self) -> &'static str;
    async fn usage(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<EngineUsage>>;
    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView>;
    async fn thread_accounts(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<ThreadAccount>>;
    async fn topic_cost(&self, state: &AppState, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost>;
    async fn limits(&self, now_ms: i64) -> Result<Limits, String>;
    fn limits_file_fallback(&self) -> bool {
        false
    }
    /// The engines a usage service can report, named when it has not answered yet.
    fn engines(&self) -> &'static [&'static str] {
        &[]
    }
    /// The engines it holds without reporting them: their sign-in is not read either.
    fn also_holds(&self) -> &'static [&'static str] {
        &[]
    }
}

pub fn from_config(config: &Config) -> Arc<dyn UsageSource> {
    let proxy: Option<Arc<dyn UsageSource>> = match &config.usage {
        UsageConfig::None => None,
        UsageConfig::Meter { url, key_path } => Some(Arc::new(Meter::new(Arc::new(HttpJson::new("meter", url, KeySource::File { path: key_path.clone(), private: false }))))),
        UsageConfig::Ccflare { url, key } => Some(Arc::new(Ccflare::new(Arc::new(HttpJson::new("ccflare", url, key.clone()))))),
    };
    let mut readers: Vec<Arc<dyn sign_in::SignInReader>> = Vec::new();
    if config.sign_in_readers {
        readers.push(Arc::new(claude_limits::ClaudeReader::new(config.claude_bin.clone())));
        readers.push(Arc::new(codex_limits::CodexReader));
    }
    Arc::new(router::Router::new(proxy, sign_in::SignIn::new(readers)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    mod programs {
        #![allow(dead_code)]
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/programs.rs"));
    }
    use programs::{fake_program, sh_path};

    #[cfg(unix)]
    #[tokio::test]
    async fn a_ccflare_key_readable_by_others_is_refused_before_any_request() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "secret-value\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::File { path: key.clone(), private: true });
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.contains("chmod 600") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&key));
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(key_is_private(&key));
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(!err.contains("chmod") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&dir.path().join("none")));
    }

    #[tokio::test]
    async fn a_failed_request_says_whether_it_timed_out_or_could_not_connect_and_why() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "k\n").unwrap();
        crate::platform::files::restrict(&key).unwrap();
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::File { path: key.clone(), private: true });
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.starts_with("error sending request") && err.contains("(connect)") && err.contains(if cfg!(windows) { "actively refused" } else { "Connection refused" }), "{err}");

        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow = HttpJson { client: reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap(), ..HttpJson::new("ccflare", &format!("http://{}", silent.local_addr().unwrap()), KeySource::File { path: key, private: true }) };
        let err = slow.get("/api/me/bar").await.unwrap_err();
        assert!(err.starts_with("error sending request") && err.contains("(timeout)") && err.contains("timed out"), "{err}");
    }

    async fn serve_accepting(accepted: Arc<std::sync::Mutex<String>>) -> String {
        use axum::http::{HeaderMap, StatusCode};
        let app = axum::Router::new().route(
            "/api/me/bar",
            axum::routing::get(move |headers: HeaderMap| {
                let accepted = accepted.clone();
                async move {
                    let sent = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    if sent == format!("Bearer {}", accepted.lock().unwrap()) { (StatusCode::OK, "{\"ok\":true}") } else { (StatusCode::UNAUTHORIZED, "{}") }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn fake_keytool(dir: &std::path::Path) -> Vec<String> {
        let script = fake_program(dir, "keytool", &format!("echo run >> {0}/runs\ncat {0}/value", sh_path(dir)));
        vec![script.display().to_string(), "key".into(), "claude-code".into()]
    }

    fn runs(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("runs")).unwrap_or_default().lines().count()
    }

    #[tokio::test]
    async fn the_key_command_is_cached_and_rerun_on_a_401_or_once_expired() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("value"), "k1\n").unwrap();
        let accepted = Arc::new(std::sync::Mutex::new("k1".to_string()));
        let base = serve_accepting(accepted.clone()).await;
        let api = HttpJson::new("ccflare", &base, KeySource::Command(fake_keytool(dir.path())));
        assert_eq!(api.get("/api/me/bar").await.unwrap(), serde_json::json!({"ok": true}));
        api.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 1, "cached in memory");

        std::fs::write(dir.path().join("value"), "k2\n").unwrap();
        *accepted.lock().unwrap() = "k2".into();
        api.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 2, "a 401 runs the command again, once");

        *accepted.lock().unwrap() = "k3".into();
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert_eq!((err.as_str(), runs(dir.path())), ("ccflare answered 401 Unauthorized", 3));

        let short = HttpJson::new("ccflare", &base, KeySource::Command(fake_keytool(dir.path()))).with_key_ttl(std::time::Duration::from_millis(50));
        std::fs::write(dir.path().join("value"), "k3\n").unwrap();
        short.get("/api/me/bar").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        short.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 5, "an expired key is asked again");
        assert!(!dir.path().join("key").exists() && std::fs::read_dir(dir.path()).unwrap().count() == if cfg!(windows) { 4 } else { 3 }, "nothing written but the fake's own files");
    }

    #[tokio::test]
    async fn a_failing_key_command_says_so_without_its_output() {
        let dir = tempfile::tempdir().unwrap();
        let script = fake_program(dir.path(), "keytool", "echo secret-value\nexit 3");
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::Command(vec![script.display().to_string()]));
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.contains("gave no key") && !err.contains("secret-value"), "{err}");
        let missing = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::Command(vec![dir.path().join("none").display().to_string()]));
        assert!(missing.get("/api/me/bar").await.unwrap_err().contains("did not start"));
    }
}
