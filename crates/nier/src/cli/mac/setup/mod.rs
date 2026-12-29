//! `nier setup` on a Mac: what `install.sh` does on Linux.

mod install;
mod status;
mod uninstall;

pub use install::install;
pub use status::status;
pub use uninstall::uninstall;

use super::env::{self, Env};
use super::service::Launchd;
use crate::services::procs::ProcessLister;
use crate::services::update::programs::APP;
use std::path::{Path, PathBuf};

pub const FEED_URL: &str = "https://github.com/rom618/nier/releases/download/latest-macos";
const APP_ID: &str = "app.nier.client";

/// Where everything of one user's installation is.
pub struct Places {
    home: PathBuf,
    /// The environment launchd gives the server, `nier.env` included.
    env: Env,
    /// The `PATH` of the shell setup runs in.
    shell_path: String,
    launchd: Launchd,
    processes: Box<dyn ProcessLister>,
}

impl Places {
    pub fn new(home: PathBuf, shell_path: String, launchd: Launchd, processes: Box<dyn ProcessLister>) -> anyhow::Result<Self> {
        let env = env::build(&home, [], &env::settings(&home)?);
        Ok(Self { home, env, shell_path, launchd, processes })
    }

    fn reload(&mut self) -> anyhow::Result<()> {
        self.env = env::build(&self.home, [], &env::settings(&self.home)?);
        Ok(())
    }

    fn path_or(&self, name: &str, default: &str) -> PathBuf {
        self.env.text(name).filter(|v| !v.is_empty()).map_or_else(|| self.home.join(default), PathBuf::from)
    }

    fn lib(&self) -> PathBuf {
        self.path_or("NIER_UPDATE_DIR", ".local/lib/nier")
    }

    fn current(&self) -> PathBuf {
        self.lib().join("current")
    }

    fn nier(&self) -> PathBuf {
        self.current().join("nier")
    }

    /// The command a terminal finds.
    fn link(&self) -> PathBuf {
        self.home.join(".local/bin/nier")
    }

    fn app(&self) -> PathBuf {
        self.home.join(APP)
    }

    fn app_is_ours(&self) -> bool {
        std::fs::read_to_string(self.app().join("Contents/Info.plist")).is_ok_and(|info| info.contains(APP_ID))
    }

    fn claude_json(&self) -> PathBuf {
        self.path_or("NIER_CLAUDE_JSON", ".claude.json")
    }

    fn trusted_folders(&self) -> [PathBuf; 3] {
        [self.path_or("NIER_TOPICS", ".local/share/nier/topics"), self.path_or("NIER_SCRATCH", ".cache/nier/topics"), self.path_or("NIER_REPOS", ".cache/nier/repos")].map(|folder| crate::platform::real_path(&folder))
    }

    /// What uninstall keeps unless `--purge` is given.
    fn data(&self) -> [PathBuf; 4] {
        [".local/share/nier", ".cache/nier", ".config/nier", ".local/state/nier"].map(|folder| self.home.join(folder))
    }

    /// What the window's web view keeps, under the application's id.
    fn web_view_data(&self) -> [PathBuf; 2] {
        ["Library/WebKit", "Library/Caches"].map(|folder| self.home.join(folder).join(APP_ID))
    }

    fn address(&self) -> String {
        self.env.text("NIER_HTTP").unwrap_or_default()
    }

    /// The program `name` on the server's `PATH`, where the server will look for it.
    fn on_path(&self, name: &str) -> Option<PathBuf> {
        let path = self.env.text("PATH")?;
        path.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| p.is_file())
    }

    fn claude(&self) -> Option<PathBuf> {
        match self.env.text("NIER_CLAUDE_BIN").filter(|v| !v.is_empty()) {
            Some(set) => Some(PathBuf::from(set)).filter(|p| p.is_file()),
            None => self.on_path("claude"),
        }
    }

    fn tmux(&self) -> Option<PathBuf> {
        self.on_path("tmux")
    }

    /// What the person has yet to do, in one line; `None` when nothing is missing.
    fn missing(&self) -> Option<String> {
        let mut missing = Vec::new();
        if self.tmux().is_none() {
            missing.push("tmux (brew install tmux, then nier setup install)".to_string());
        }
        if self.claude().is_none() {
            missing.push("Claude Code (install it and sign in, then nier setup install)".to_string());
        }
        let bin = self.home.join(".local/bin");
        if !self.shell_path.split(':').any(|d| Path::new(d) == bin) {
            missing.push(format!("{} on your PATH", self.short(&bin)));
        }
        (!missing.is_empty()).then(|| format!("missing: {}", missing.join("; ")))
    }

    fn short(&self, path: &Path) -> String {
        path.strip_prefix(&self.home).map_or_else(|_| path.display().to_string(), |below| format!("~/{}", below.display()))
    }
}

#[cfg(target_os = "macos")]
pub async fn run() -> anyhow::Result<()> {
    use crate::cli::setup_args::{Command, parse};
    let args: Vec<String> = std::env::args().skip(2).collect();
    let command = parse(&args).map_err(anyhow::Error::msg)?;
    let home = crate::platform::dirs::home_opt().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let launchd = Launchd::of_user(&home);
    let mut places = Places::new(home, std::env::var("PATH").unwrap_or_default(), launchd, Box::new(crate::services::procs::ProcFs))?;
    let say = |line: &str| println!("{line}");
    match command {
        Command::Install(options) => install(&mut places, &options, &say).await,
        Command::Uninstall { purge, after: _ } => uninstall(&places, purge, &say).await,
        Command::Status => status(&places, &say).await,
    }
}

#[cfg(test)]
mod tests;
