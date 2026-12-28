use super::{SCAN_INTERVAL_SECS, ScanReport, scan};
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};

/// The scan that runs by itself, only once the person made the private paths file; None without it.
pub async fn scan_if_enabled(state: &AppState) -> ServiceResult<Option<ScanReport>> {
    if matches!(state.config.private_paths_file.try_exists(), Ok(false)) {
        return Ok(None);
    }
    scan(state, false).await.map(Some)
}

pub fn spawn_scanner(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut disabled_logged = false;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            match scan_if_enabled(&state).await {
                Ok(None) => {
                    if !disabled_logged {
                        tracing::info!("transcript scan off: no private paths file");
                        disabled_logged = true;
                    }
                }
                Ok(Some(r)) => {
                    disabled_logged = false;
                    tracing::info!(target: "applog", component = "transcripts", found = r.found, linked = r.linked, imported = r.imported_events, redacted = r.redacted_events, unsorted_groups = r.unsorted_groups, "transcript scan done");
                }
                Err(ServiceError::Conflict(msg)) => {
                    if !disabled_logged {
                        tracing::info!("transcript scan disabled: {msg}");
                        disabled_logged = true;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "transcript scan failed"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(SCAN_INTERVAL_SECS)).await;
        }
    })
}
