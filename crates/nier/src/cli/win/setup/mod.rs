//! `nier setup`: what `install.sh` does on Linux.

mod install;
mod probe;
pub mod registry;
mod shortcut;
mod status;
mod uninstall;

pub use crate::cli::setup_args::{Command, Options, parse};
pub use probe::processes_under;

use crate::cli::win::supervisor::env::{self, Env};
use crate::platform::{dirs, files};
use registry::Registry;
use std::path::{Path, PathBuf};

pub const FEED_URL: &str = "https://github.com/rom618/nier/releases/download/latest-windows";

/// Where everything of one user's installation is.
struct Places {
    home: PathBuf,
    appdata: PathBuf,
    local_appdata: PathBuf,
    /// The environment the supervisor gives the server, `nier.env` included.
    env: Env,
    registry: Registry,
}

impl Places {
    fn new() -> anyhow::Result<Self> {
        let home = dirs::home_opt().ok_or_else(|| anyhow::anyhow!("USERPROFILE is not set"))?;
        let appdata = std::env::var_os("APPDATA").map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from);
        let local_appdata = std::env::var_os("LOCALAPPDATA").map_or_else(|| home.join("AppData").join("Local"), PathBuf::from);
        let env = env::build(&home)?;
        Ok(Self { home, appdata, local_appdata, env, registry: Registry::from_env() })
    }

    fn under_home(&self, parts: &[&str]) -> PathBuf {
        parts.iter().fold(self.home.clone(), |dir, part| dir.join(part))
    }

    fn lib(&self) -> PathBuf {
        self.env.update_dir(&self.home)
    }

    fn current(&self) -> PathBuf {
        self.lib().join("current")
    }

    /// A program setup copies out of the release, at the top of the folder.
    fn program(&self, stem: &str) -> PathBuf {
        self.lib().join(files::exe_name(stem))
    }

    fn nier(&self) -> PathBuf {
        self.current().join(files::exe_name("nier"))
    }

    fn bin(&self) -> PathBuf {
        self.under_home(&[".local", "bin"])
    }

    fn command_file(&self) -> PathBuf {
        self.bin().join("nier.cmd")
    }

    /// Relative to the file when it can be: `cmd` reads it in the console's code page, which may lack the user's name.
    fn command_text(&self) -> String {
        if self.lib() == self.under_home(&[".local", "lib", "nier"]) {
            "@\"%~dp0..\\lib\\nier\\current\\nier.exe\" %*\r\n".into()
        } else {
            format!("@\"{}\" %*\r\n", self.nier().display())
        }
    }

    fn command_is_ours(&self, text: &str) -> bool {
        text == self.command_text() || text.contains(r"lib\nier\current\nier.exe")
    }

    fn shortcut(&self) -> PathBuf {
        ["Microsoft", "Windows", "Start Menu", "Programs", "Nier.lnk"].iter().fold(self.appdata.clone(), |dir, part| dir.join(part))
    }

    fn shortcut_is_ours(&self) -> bool {
        self.shortcut().is_file() && shortcut::target(&self.shortcut()).is_ok_and(|target| probe::same_file(&target, &self.program("nier-client")))
    }

    /// What the `Run` value holds.
    fn run_command(&self) -> String {
        format!("\"{}\"", self.program("nierw").display())
    }

    fn runs_ours(&self, value: &str) -> bool {
        same(value, &self.program("nierw"))
    }

    fn uninstall_command(&self) -> String {
        format!("\"{}\" setup uninstall", self.nier().display())
    }

    /// The uninstall entry is free, or names this folder.
    fn entry_is_ours(&self) -> std::io::Result<bool> {
        let location = self.registry.text(registry::UNINSTALL_KEY, "InstallLocation")?;
        Ok(location.is_none_or(|at| same(&at, &self.lib())))
    }

    fn app_id_values(&self) -> [(&'static str, String); 2] {
        [("DisplayName", registry::NAME.into()), ("IconUri", self.current().join("icon.png").to_string_lossy().into_owned())]
    }

    fn app_id_registered(&self) -> std::io::Result<bool> {
        for (name, value) in self.app_id_values() {
            if self.registry.text(registry::APP_ID_KEY, name)?.as_deref() != Some(value.as_str()) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn register_app_id(&self) -> std::io::Result<()> {
        for (name, value) in self.app_id_values() {
            self.registry.set_text(registry::APP_ID_KEY, name, registry::REG_SZ, &value)?;
        }
        Ok(())
    }

    /// What Windows runs for a `nier:` link.
    fn link_command(&self) -> String {
        format!("\"{}\" --link \"%1\"", self.program("nier-client").display())
    }

    /// `nier:` starts this installation for the user, or nobody holds it, for the user or for the whole machine.
    fn protocol_is_ours(&self) -> std::io::Result<bool> {
        if !self.registry.has(registry::PROTOCOL_KEY)? {
            return Ok(!self.registry.machine_has(registry::PROTOCOL_KEY)?);
        }
        let command = self.registry.text(registry::PROTOCOL_COMMAND_KEY, "")?;
        Ok(command.is_some_and(|c| c.to_lowercase() == self.link_command().to_lowercase()))
    }

    /// The command comes first: a key with it is already this installation's, should the writing stop there.
    fn protocol_values(&self) -> [(&'static str, &'static str, String); 2] {
        [(registry::PROTOCOL_COMMAND_KEY, "", self.link_command()), (registry::PROTOCOL_KEY, registry::PROTOCOL_VALUE, String::new())]
    }

    fn protocol_registered(&self) -> std::io::Result<bool> {
        for (key, name, value) in self.protocol_values() {
            if self.registry.text(key, name)?.as_deref() != Some(value.as_str()) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn register_protocol(&self) -> std::io::Result<()> {
        for (key, name, value) in self.protocol_values() {
            self.registry.set_text(key, name, registry::REG_SZ, &value)?;
        }
        Ok(())
    }

    fn settings_file(&self) -> PathBuf {
        env::file(&self.home)
    }

    fn address(&self) -> String {
        self.env.text("NIER_HTTP").unwrap_or_default()
    }

    fn path_or(&self, name: &str, default: &[&str]) -> PathBuf {
        self.env.get(name).filter(|v| !v.is_empty()).map_or_else(|| self.under_home(default), PathBuf::from)
    }

    fn claude_json(&self) -> PathBuf {
        self.path_or("NIER_CLAUDE_JSON", &[".claude.json"])
    }

    fn trusted_folders(&self) -> [PathBuf; 3] {
        [
            self.path_or("NIER_TOPICS", &[".local", "share", "nier", "topics"]),
            self.path_or("NIER_SCRATCH", &[".cache", "nier", "topics"]),
            self.path_or("NIER_REPOS", &[".cache", "nier", "repos"]),
        ]
    }

    /// What uninstall keeps unless `--purge` is given.
    fn data(&self) -> [PathBuf; 4] {
        let folders: [&[&str]; 4] = [&[".local", "share", "nier"], &[".cache", "nier"], &[".config", "nier"], &[".local", "state", "nier"]];
        folders.map(|parts| self.under_home(parts))
    }

    /// What the desktop client's web view keeps, under its app id: its cache and the window's own preferences.
    fn web_view_data(&self) -> PathBuf {
        self.local_appdata.join("app.nier.client")
    }

    fn short(&self, path: &Path) -> String {
        path.strip_prefix(&self.home).map_or_else(|_| path.display().to_string(), |below| format!(r"%USERPROFILE%\{}", below.display()))
    }

    /// Whether one entry of a `Path` list is `folder`.
    fn names(&self, entry: &str, folder: &Path) -> bool {
        const VARIABLE: &str = "%USERPROFILE%";
        let expanded = match entry.get(..VARIABLE.len()) {
            Some(start) if start.eq_ignore_ascii_case(VARIABLE) => format!("{}{}", self.home.display(), &entry[VARIABLE.len()..]),
            _ => entry.to_string(),
        };
        same(&expanded, folder)
    }
}

fn same(text: &str, path: &Path) -> bool {
    let plain = |t: &str| t.trim().trim_matches('"').trim_end_matches('\\').to_lowercase();
    plain(text) == plain(&path.to_string_lossy())
}

/// Appends an entry, keeping the list's own trailing separator.
fn add_entry(list: &str, entry: &str) -> String {
    match list {
        "" => entry.to_string(),
        _ if list.ends_with(';') => format!("{list}{entry};"),
        _ => format!("{list};{entry}"),
    }
}

fn remove_entry(list: &str, entry: &str) -> String {
    list.split(';').filter(|e| *e != entry).collect::<Vec<_>>().join(";")
}

/// The server calls this at start: an update from the app runs no setup, and the release before it may not know the key.
pub fn register_after_update() -> anyhow::Result<()> {
    let places = Places::new()?;
    let installed = places.registry.text(registry::UNINSTALL_KEY, "InstallLocation")?;
    if !installed.is_some_and(|at| same(&at, &places.lib())) {
        return Ok(());
    }
    if !places.app_id_registered()? {
        places.register_app_id()?;
    }
    if places.protocol_is_ours()? && !places.protocol_registered()? {
        places.register_protocol()?;
    }
    Ok(())
}

pub async fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let command = parse(&args).map_err(anyhow::Error::msg)?;
    let mut places = Places::new()?;
    match command {
        Command::Install(options) => install::run(&mut places, &options).await,
        Command::Uninstall { purge, after } => uninstall::run(&places, purge, after).await,
        Command::Status => status::run(&places).await,
    }
}
