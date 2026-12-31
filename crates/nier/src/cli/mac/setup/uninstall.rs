//! `nier setup uninstall`: stops Nier, then undoes each action of install. Data stays unless `--purge` is given.

use super::Places;
use crate::cli::mac::service::Agent;
use crate::cli::setup_common::{mcp_command, output};
use crate::services::update::{self, STATE_FILE};
use std::io;
use std::path::Path;
use std::process::Stdio;

/// Removes a file, a link or a folder; nothing there is nothing to do.
fn remove(path: &Path, say: &dyn Fn(&str), places: &Places) -> anyhow::Result<()> {
    let removed = match path.symlink_metadata() {
        Ok(found) if found.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Ok(()) => say(&format!("remove {}", places.short(path))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => anyhow::bail!("cannot remove {}: {e}", path.display()),
    }
    Ok(())
}

async fn stop(places: &Places, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    for agent in [Agent::Server, Agent::Update, Agent::Tmux] {
        places.launchd.stop(agent)?;
        remove(&places.launchd.file(agent), say, places)?;
    }
    // The agents' terminals outlive their launchd agent. No server to end is not a failure.
    if let Some(tmux) = places.tmux() {
        let ended = tokio::process::Command::new(tmux).args(["-L", "nier", "kill-server"]).envs(&places.env.vars).stdin(Stdio::null()).output().await?;
        if ended.status.success() {
            say("end the agents' terminals");
        }
    }
    Ok(())
}

async fn forget_mcp(places: &Places, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    let Some(claude) = places.claude() else { return Ok(()) };
    if mcp_command(&claude).await.is_some_and(|c| Path::new(&c) == places.nier()) {
        output(&claude, &["mcp", "remove", "nier", "-s", "user"], None).await.ok_or_else(|| anyhow::anyhow!("{} mcp remove failed", claude.display()))?;
        say("remove nier from your Claude Code (user scope)");
    }
    Ok(())
}

pub async fn uninstall(places: &Places, purge: bool, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    let lib = places.lib();
    if update::in_progress(&lib) {
        anyhow::bail!("an update is running: try again when it has ended");
    }
    stop(places, say).await?;
    forget_mcp(places, say).await?;
    if std::fs::read_link(places.link()).is_ok_and(|to| to == places.nier()) {
        remove(&places.link(), say, places)?;
    }
    if places.app_is_ours() {
        remove(&places.app(), say, places)?;
    }
    for part in ["current", "releases", STATE_FILE] {
        remove(&lib.join(part), say, places)?;
    }
    // Only what Nier put there goes: the folder stays while it holds anything else.
    let _ = std::fs::remove_dir(&lib);
    if purge {
        for folder in places.data().into_iter().chain(places.web_view_data()) {
            remove(&folder, say, places)?;
        }
        say("uninstalled, with your data");
    } else {
        say("uninstalled; your topics and settings stay (nier setup uninstall --purge removes them)");
    }
    Ok(())
}
