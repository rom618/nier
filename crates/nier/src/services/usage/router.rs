//! The one source Nier asks: a usage service for the engines it holds, the tool's own sign-in for the others.

use crate::AppState;
use crate::error::ServiceResult;
use crate::services::stats::ThreadAccount;
use crate::services::usage::sign_in::SignIn;
use crate::services::usage::{AccountState, AccountUsage, EngineUsage, Limits, StatsView, TopicCost, UsageFrom, UsageSource, claude_limits, sign_in_page};
use crate::services::usage::view::engine_rank;
use crate::util::sync::lock;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};

pub struct Router {
    proxy: Option<Arc<dyn UsageSource>>,
    sign_in: SignIn,
    /// The engines of the service's last good answer.
    answered: Mutex<Option<Vec<String>>>,
}

impl Router {
    pub fn new(proxy: Option<Arc<dyn UsageSource>>, sign_in: SignIn) -> Self {
        Self { proxy, sign_in, answered: Mutex::new(None) }
    }
}

fn unreachable_service(proxy: &dyn UsageSource, key: &str, why: &str, now_ms: i64) -> EngineUsage {
    let account = AccountUsage { name: None, state: AccountState::Failed { message: why.to_string() }, windows: Vec::new(), read_at: None };
    let from = if proxy.name() == "ccflare" { UsageFrom::Pool } else { UsageFrom::Proxy };
    EngineUsage::of_accounts(key, from, vec![account], now_ms)
}

#[async_trait]
impl UsageSource for Router {
    fn name(&self) -> &'static str {
        self.proxy.as_ref().map_or("none", |p| p.name())
    }

    async fn usage(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<EngineUsage>> {
        let mut engines = Vec::new();
        let mut held: Vec<String> = Vec::new();
        if let Some(proxy) = &self.proxy {
            let (answer, failed) = match proxy.usage(state, now_ms).await {
                Ok(list) => (Some(list), None),
                Err(e) => (None, Some(e.to_string())),
            };
            let keys = match &answer {
                Some(list) => {
                    let keys: Vec<String> = list.iter().map(|e| e.key.clone()).collect();
                    *lock(&self.answered) = Some(keys.clone());
                    keys
                }
                None => lock(&self.answered).clone().unwrap_or_else(|| proxy.engines().iter().map(|k| k.to_string()).collect()),
            };
            engines = match failed {
                Some(why) => keys.iter().map(|k| unreachable_service(proxy.as_ref(), k, &format!("the usage service did not answer: {why}"), now_ms)).collect(),
                None => answer.unwrap_or_default(),
            };
            held = keys;
            held.extend(proxy.also_holds().iter().map(|k| k.to_string()));
        }
        engines.extend(self.sign_in.engines(state, now_ms, &held).await);
        engines.sort_by_key(|e| engine_rank(&e.key));
        Ok(engines)
    }

    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView> {
        match &self.proxy {
            Some(proxy) => proxy.stats(state, now_ms).await,
            None => sign_in_page::page(&state.pool, now_ms, claude_limits::week_reset(&state.pool, now_ms).await?).await,
        }
    }

    async fn thread_accounts(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<ThreadAccount>> {
        match &self.proxy {
            Some(proxy) => proxy.thread_accounts(state, now_ms).await,
            None => Ok(Vec::new()),
        }
    }

    async fn topic_cost(&self, state: &AppState, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost> {
        match &self.proxy {
            Some(proxy) => proxy.topic_cost(state, topic_id, now_ms).await,
            None => sign_in_page::topic_cost(&state.pool, topic_id, now_ms).await,
        }
    }

    async fn limits(&self, now_ms: i64) -> Result<Limits, String> {
        match &self.proxy {
            Some(proxy) => proxy.limits(now_ms).await,
            None => Err("no usage service".into()),
        }
    }

    fn limits_file_fallback(&self) -> bool {
        self.proxy.as_ref().is_some_and(|p| p.limits_file_fallback())
    }
}
