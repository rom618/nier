//! A rules repository: `nier.json` and the texts it lists. Only those texts are read; nothing in the repository is run.

mod files;
mod git;
mod manifest;

pub use git::{clean, prune, read_address};

use crate::util::said::shown;
use crate::engine::EngineKind;
use crate::platform::dirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "nier.json";
const NOT_A_REPOSITORY: &str = shown!("Not a rules repository: no nier.json at its top");

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub name: String,
    pub title: String,
    /// The company's rules have no off box.
    pub company: bool,
    /// Engines that already have these texts from the organisation's own installer.
    pub loaded_by: Vec<String>,
    pub rules: Vec<RepoRule>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoRule {
    pub id: String,
    pub title: String,
    /// What the agents it is for receive.
    pub text: String,
    /// The id of a habit or coding rule of Nier it is sent instead of.
    pub replaces: Option<String>,
    pub main: bool,
    pub subagents: bool,
    pub chat: bool,
    /// Empty: every engine, and every system.
    pub engines: Vec<String>,
    pub os: Vec<String>,
    /// Offered with the coding rules: off until the person ticks it.
    pub proposed: bool,
    pub tick: bool,
    pub why: String,
    /// The setting it waits for, which this version of Nier does not know.
    pub value: Option<String>,
    /// The folder of the pages its text tells to open.
    pub pages: Option<PathBuf>,
}

impl RepoRule {
    pub fn runs_here(&self) -> bool {
        self.os.is_empty() || self.os.iter().any(|os| os == std::env::consts::OS)
    }

    pub fn on_engine(&self, engine: &str) -> bool {
        self.engines.is_empty() || self.engines.iter().any(|e| engine_id(e) == engine)
    }
}

/// The names a repository may give an engine, as Nier spells them.
pub fn engine_id(name: &str) -> &str {
    match name {
        "antigravity" => EngineKind::Agy.id(),
        "claude" => EngineKind::ClaudeCode.id(),
        other => other,
    }
}

pub struct Read {
    pub repo: Repo,
    /// What the repository holds that Nier does not use.
    pub left_aside: Vec<String>,
}

/// `~/...` is the person's home folder.
pub fn expand(address: &str) -> PathBuf {
    match address.strip_prefix("~/") {
        Some(rest) => crate::config::home().join(rest),
        None => PathBuf::from(address),
    }
}

/// Reads a repository laid out on disk. Refused whole, with every reason, when anything in it breaks a check.
pub fn read_folder(folder: &Path) -> Result<Read, Vec<String>> {
    let root = dirs::canonical(folder).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => vec![format!("Nothing found at {}", folder.display())],
        _ => vec![format!("{}: {e}", folder.display())],
    })?;
    if !root.join(MANIFEST).exists() {
        return Err(vec![NOT_A_REPOSITORY.into()]);
    }
    manifest::read(&root)
}
