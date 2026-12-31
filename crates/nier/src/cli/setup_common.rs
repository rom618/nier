//! What `nier setup` does the same way on Windows and on a Mac.

use crate::platform::files;
use crate::services::update::programs::copy_tree;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// The line of `nier.env` that says where updates come from.
pub const SETTING: &str = "NIER_UPDATE_URL";
pub const TRUST_VERIFY_WAIT: Duration = Duration::from_millis(500);
/// How long a server just started may take to answer.
pub const ANSWER_WAIT: Duration = Duration::from_secs(60);
const TOOL_WAIT: Duration = Duration::from_secs(20);
const HEALTH_WAIT: Duration = Duration::from_secs(5);

/// The name a release gives itself, safe to use as a folder name.
pub fn build_of(dir: &Path) -> anyhow::Result<String> {
    let file = dir.join("BUILD");
    let build = std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("cannot read {}: {e}", file.display()))?;
    let build = build.trim();
    let plain = !build.starts_with('.') && build.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if build.is_empty() || !plain {
        anyhow::bail!("{} does not hold a valid build", file.display());
    }
    Ok(build.to_string())
}

/// The release's `UPDATE_URL` file: an address, or `off`.
pub fn own_updates(release: &Path) -> anyhow::Result<Option<String>> {
    let file = release.join("UPDATE_URL");
    match std::fs::read_to_string(&file) {
        Ok(text) if text.trim() == "off" => Ok(Some(String::new())),
        Ok(text) => Ok(Some(text.trim().trim_end_matches('/').to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("cannot read {}: {e}", file.display())),
    }
}

/// The release appears under its name only when complete.
pub fn copy_release(from: &Path, to: &Path, rename: fn(&Path, &Path) -> io::Result<()>) -> anyhow::Result<()> {
    if to.join(files::exe_name("nier")).is_file() {
        return Ok(());
    }
    if to.exists() {
        anyhow::bail!("{} exists without a {}: remove it and install again", to.display(), files::exe_name("nier"));
    }
    let mut name = to.as_os_str().to_owned();
    name.push(".tmp");
    let fresh = PathBuf::from(name);
    if fresh.exists() {
        std::fs::remove_dir_all(&fresh)?;
    }
    copy_tree(from, &fresh)?;
    rename(&fresh, to)?;
    Ok(())
}

/// The standard output of a program that ends well.
pub async fn output(program: &Path, args: &[&str], path: Option<String>) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(crate::platform::service::CREATE_NO_WINDOW);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let out = tokio::time::timeout(TOOL_WAIT, command.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The command of the MCP server `nier` in the person's Claude Code, `None` when there is none.
pub async fn mcp_command(claude: &Path) -> Option<String> {
    let text = output(claude, &["mcp", "get", "nier"], None).await?;
    Some(text.lines().find_map(|l| l.trim().strip_prefix("Command: ")).unwrap_or_default().to_string())
}

/// The body of `/api/health` when it answers with success.
pub async fn health(address: &str) -> Option<serde_json::Value> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().timeout(HEALTH_WAIT).no_proxy().build().ok()?;
    let answer = client.get(format!("http://{address}/api/health")).send().await.ok()?.error_for_status().ok()?;
    answer.json().await.ok()
}
