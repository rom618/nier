//! `nier setup status`: what is installed and what Nier finds on this machine. No value of `nier.env` is printed.

use super::Places;
use crate::cli::mac::env;
use crate::cli::mac::service::Agent;
use crate::cli::setup_common::{health, mcp_command, output};
use crate::services::folder_trust;
use crate::cli::settings;

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

async fn server(places: &Places, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    match places.launchd.state(Agent::Server)? {
        Some((state, Some(pid))) => say(&format!("server: {state} (pid {pid})")),
        Some((state, None)) => say(&format!("server: {state}")),
        None => say("server: stopped, launchd does not run it"),
    }
    match health(&places.address()).await {
        Some(body) => say(&format!("health: ok, build {}", body["build"].as_str().unwrap_or("unknown"))),
        None => say(&format!("health: no answer from http://{}/api/health", places.address())),
    }
    Ok(())
}

async fn programs(places: &Places, say: &dyn Fn(&str)) {
    match places.claude() {
        Some(claude) => {
            let version = output(&claude, &["--version"], None).await;
            say(&format!("claude: {} ({})", places.short(&claude), version.as_deref().unwrap_or("version unknown")));
            say(&format!("mcp nier: {}", mcp_command(&claude).await.map_or_else(|| "not registered".into(), |c| format!("registered ({c})"))));
        }
        None => say("claude: not found"),
    }
    say(&format!("tmux: {}", places.tmux().map_or_else(|| "not found".into(), |p| places.short(&p))));
    say(&format!("application in {}: {}", places.short(&places.app()), yes(places.app_is_ours())));
}

pub async fn status(places: &Places, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    match std::fs::read_to_string(places.current().join("BUILD")) {
        Ok(build) if places.nier().is_file() => say(&format!("installed: release {} in {}", build.trim(), places.short(&places.lib()))),
        _ => say(&format!("installed: no release in {}", places.short(&places.lib()))),
    }
    server(places, say).await?;
    programs(places, say).await;
    match env::read_settings(&places.home)? {
        text if text.is_empty() => say("nier.env: missing or empty"),
        text => say(&format!("nier.env: {}", settings::parse(&text).0.into_iter().map(|(name, _)| name).collect::<Vec<_>>().join(" "))),
    }
    for folder in places.trusted_folders() {
        let trusted = folder_trust::missing(&places.claude_json(), &[&folder])?.is_empty();
        say(&format!("trust {}: {}", places.short(&folder), yes(trusted)));
    }
    say(&format!("starts at login: {}", yes(places.launchd.file(Agent::Server).is_file())));
    if let Some(missing) = places.missing() {
        say(&missing);
    }
    Ok(())
}
