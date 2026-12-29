//! The environment of the server: launchd's, then the values of the systemd unit, then `nier.env`.

use crate::util::envfile;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

const UNIT: &str = include_str!("../../../../../deploy/nier.service");
/// Where Homebrew and the system keep their programs: launchd gives an agent only the system's.
const SYSTEM_PATH: [&str; 6] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
/// launchd gives no locale, and `tmux` then writes `_` for every character that is not ASCII.
const LOCALE: (&str, &str) = ("LC_CTYPE", "UTF-8");

pub struct Env {
    pub vars: BTreeMap<OsString, OsString>,
    /// Lines of `nier.env` that set nothing, by number: their text may hold a secret.
    pub ignored: Vec<usize>,
}

impl Env {
    pub fn text(&self, name: &str) -> Option<String> {
        self.vars.get(std::ffi::OsStr::new(name)).map(|v| v.to_string_lossy().into_owned())
    }

    fn set(&mut self, name: impl Into<OsString>, value: impl Into<OsString>) {
        self.vars.insert(name.into(), value.into());
    }
}

/// The `PATH` of the unit under this home, then Homebrew's and the system's.
pub fn path(home: &Path) -> String {
    let unit = UNIT.lines().find_map(|l| l.trim().strip_prefix("Environment=PATH=")).unwrap_or_default();
    let mine = unit.split(':').filter_map(|p| p.strip_prefix("%h/")).map(|p| home.join(p).to_string_lossy().into_owned());
    mine.chain(SYSTEM_PATH.map(String::from)).collect::<Vec<_>>().join(":")
}

pub fn file(home: &Path) -> PathBuf {
    home.join(".config").join("nier").join("nier.env")
}

/// The text of `nier.env`; a missing file sets nothing.
pub fn settings(home: &Path) -> io::Result<String> {
    let path = file(home);
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        read => read.map_err(|e| io::Error::new(e.kind(), format!("cannot read {}: {e}", path.display()))),
    }
}

pub fn build(home: &Path, inherited: impl IntoIterator<Item = (OsString, OsString)>, settings: &str) -> Env {
    let mut env = Env { vars: inherited.into_iter().collect(), ignored: Vec::new() };
    env.set("HOME", home);
    let assignments = UNIT.lines().filter_map(|l| l.trim().strip_prefix("Environment="));
    for (name, value) in assignments.filter_map(|a| a.split_once('=')) {
        match value.strip_prefix("%h/") {
            _ if name == "PATH" => env.set(name, path(home)),
            Some(below) => env.set(name, home.join(below)),
            None => env.set(name, value),
        }
    }
    env.set(LOCALE.0, LOCALE.1);
    let (vars, ignored) = envfile::parse(settings);
    for (name, value) in vars {
        env.set(name, value);
    }
    env.ignored = ignored;
    env
}

/// Gives a command typed in a terminal what the server reads in `nier.env`; a variable already set wins.
#[cfg(target_os = "macos")]
pub fn load_settings() -> anyhow::Result<()> {
    let home = crate::platform::dirs::home_opt().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    for (name, value) in envfile::parse(&settings(&home)?).0 {
        if std::env::var_os(&name).is_none() {
            // SAFETY: called first in its command, while no other thread reads the environment.
            unsafe { std::env::set_var(name, value) };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inherited() -> Vec<(OsString, OsString)> {
        [("PATH", "/usr/bin:/bin"), ("USER", "someone")].map(|(k, v)| (k.into(), v.into())).to_vec()
    }

    #[test]
    fn the_unit_gives_the_values_and_nier_env_has_the_last_word() {
        let home = Path::new("/Users/a b");
        let env = build(home, inherited(), "NIER_MODEL=sonnet\nnonsense\n");
        let at = |name: &str| env.text(name).unwrap_or_default();
        assert_eq!(at("PATH"), "/Users/a b/.local/bin:/Users/a b/.pi/agent/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin");
        assert_eq!((at("NIER_HTTP"), at("NIER_TOPICS")), ("127.0.0.1:7340".into(), "/Users/a b/.local/share/nier/topics".into()));
        assert_eq!((at("NIER_MODEL"), at("USER"), at("HOME"), at("LC_CTYPE")), ("sonnet".into(), "someone".into(), "/Users/a b".into(), "UTF-8".into()));
        assert_eq!(env.ignored, [2]);
    }

    #[test]
    fn a_missing_nier_env_is_empty_and_an_unreadable_one_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(settings(home.path()).unwrap(), "");
        std::fs::create_dir_all(file(home.path())).unwrap();
        assert!(settings(home.path()).is_err());
    }
}
