//! What `nier service` is told where there is no systemd: on Windows and on a Mac.

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const USAGE: &str = "usage: nier service start nier | stop nier | restart nier | daemon-reload | start --no-block nier-update.service | status | quit";
const HEALTH_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Status,
    DaemonReload,
    Update,
    Quit,
}

/// The same words as the updater passes to systemctl.
pub fn parse(args: &[String]) -> Result<Verb, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| !matches!(*a, "--user" | "--no-block")).collect();
    match words.as_slice() {
        ["start", "nier" | "nier.service"] => Ok(Verb::Start),
        ["start", "nier-update.service"] => Ok(Verb::Update),
        ["stop", "nier" | "nier.service"] => Ok(Verb::Stop),
        ["restart", "nier" | "nier.service"] => Ok(Verb::Restart),
        ["daemon-reload"] => Ok(Verb::DaemonReload),
        ["status"] | ["status", "nier" | "nier.service"] => Ok(Verb::Status),
        ["quit"] => Ok(Verb::Quit),
        _ => Err(USAGE.into()),
    }
}

pub async fn health_at(address: &str) -> anyhow::Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().timeout(HEALTH_WAIT).no_proxy().build()?;
    let url = format!("http://{address}/api/health");
    client.get(&url).send().await.and_then(reqwest::Response::error_for_status).map_err(|e| anyhow::anyhow!("no answer from {url}: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_updaters_words_are_understood() {
        let words = |text: &str| parse(&text.split(' ').map(String::from).collect::<Vec<_>>()).ok();
        assert_eq!(words("--user restart nier"), Some(Verb::Restart));
        assert_eq!(words("start --no-block nier-update.service"), Some(Verb::Update));
        assert_eq!(words("--user daemon-reload"), Some(Verb::DaemonReload));
        assert_eq!(words("enable nier"), None);
    }
}
