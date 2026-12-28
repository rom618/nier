//! The engines read from the tool's own sign-in, without a usage service.

use crate::AppState;
use crate::services::usage::{AccountUsage, EngineUsage, UsageFrom};
use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait SignInReader: Send + Sync {
    fn key(&self) -> &'static str;
    /// The last known answer, at once; None while nothing is known or without the program. A failure is a state.
    async fn read(&self, state: &AppState, now_ms: i64) -> Option<AccountUsage>;
}

#[derive(Default)]
pub struct SignIn {
    readers: Vec<Arc<dyn SignInReader>>,
}

impl SignIn {
    pub fn new(readers: Vec<Arc<dyn SignInReader>>) -> Self {
        Self { readers }
    }

    /// One entry for each reader that no usage service holds.
    pub async fn engines(&self, state: &AppState, now_ms: i64, held: &[String]) -> Vec<EngineUsage> {
        let mut engines = Vec::new();
        for reader in self.readers.iter().filter(|r| !held.iter().any(|h| h == r.key())) {
            if let Some(account) = reader.read(state, now_ms).await {
                engines.push(EngineUsage::of_accounts(reader.key(), UsageFrom::SignIn, vec![account], now_ms));
            }
        }
        engines
    }
}
