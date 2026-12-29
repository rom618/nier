//! The environment of the server: the user's, then the values of the systemd unit, then `nier.env`.

use crate::platform::{dirs, service};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

pub use crate::util::envfile::parse;

const UNIT: &str = include_str!("../../../../../../deploy/nier.service");

#[derive(Default)]
pub struct Env {
    pub vars: Vec<(OsString, OsString)>,
    /// Lines of `nier.env` that set nothing, by number: their text may hold a secret.
    pub ignored: Vec<usize>,
}

impl Env {
    /// Names compare without case, as Windows does.
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_os_str())
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.get(name).map(|v| v.to_string_lossy().into_owned())
    }

    pub fn set(&mut self, name: impl Into<OsString>, value: impl Into<OsString>) {
        let name = name.into();
        self.vars.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
        self.vars.push((name, value.into()));
    }

    pub fn update_dir(&self, home: &Path) -> PathBuf {
        self.get("NIER_UPDATE_DIR").filter(|v| !v.is_empty()).map_or_else(|| home.join(".local").join("lib").join("nier"), PathBuf::from)
    }
}

/// The `Environment=` values of the unit, with `%h` as this home folder.
fn apply_unit(env: &mut Env, home: &str) {
    let assignments = UNIT.lines().filter_map(|l| l.trim().strip_prefix("Environment="));
    for (name, value) in assignments.filter_map(|a| a.split_once('=')) {
        if name == "PATH" {
            // Only the folders under the home exist here; the user's own path follows.
            let mine = value.split(':').filter_map(|p| p.strip_prefix("%h/")).map(|p| format!(r"{home}\{}", p.replace('/', r"\")));
            let user = env.text("PATH");
            let path = mine.chain(user).collect::<Vec<_>>().join(&dirs::LIST_SEP.to_string());
            env.set(name, path);
        } else if let Some(below) = value.strip_prefix("%h/") {
            env.set(name, format!(r"{home}\{}", below.replace('/', r"\")));
        } else {
            env.set(name, value);
        }
    }
}

pub fn file(home: &Path) -> PathBuf {
    home.join(".config").join("nier").join("nier.env")
}

/// Read at each call, as systemd reads the file at each start. A missing file sets nothing.
pub fn build(home: &Path) -> io::Result<Env> {
    let mut env = Env::default();
    for (name, value) in service::user_environment()? {
        env.set(name, value);
    }
    env.set("USERPROFILE", home);
    apply_unit(&mut env, &home.to_string_lossy());
    let path = file(home);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(env),
        Err(e) => return Err(io::Error::new(e.kind(), format!("cannot read {}: {e}", path.display()))),
    };
    let (vars, ignored) = parse(&text);
    for (name, value) in vars {
        env.set(name, value);
    }
    env.ignored = ignored;
    Ok(env)
}
