use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

pub const LIST_SEP: char = ':';

pub fn home_opt() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn runtime_dir() -> Option<PathBuf> {
    runtime_in(std::env::var_os("XDG_RUNTIME_DIR"), home_opt())
}

fn runtime_in(set: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    set.map(PathBuf::from).or_else(|| Some(home?.join(".local/state/nier/run")))
}

pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(p)
}

/// A relative path as the API and the database spell it, with `/`.
pub fn slashed(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn hostname() -> Option<String> {
    let name = short_name(&rustix::system::uname().nodename().to_string_lossy());
    (!name.is_empty()).then_some(name)
}

pub fn machine_name() -> Option<String> {
    hostname()
}

fn short_name(name: &str) -> String {
    name.strip_suffix(".local").unwrap_or(name).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_folder_is_the_one_given_else_under_the_home() {
        let home = Some(PathBuf::from("/Users/someone"));
        assert_eq!(runtime_in(Some("/x/run".into()), home.clone()), Some(PathBuf::from("/x/run")));
        assert_eq!(runtime_in(None, home), Some(PathBuf::from("/Users/someone/.local/state/nier/run")));
        assert_eq!(runtime_in(None, None), None);
    }

    #[test]
    fn the_host_name_is_not_empty_and_has_no_local_ending() {
        assert!(hostname().is_some_and(|name| !name.is_empty() && !name.ends_with(".local")));
        assert_eq!(short_name("some-mac.local"), "some-mac");
        assert_eq!(short_name("some-mac.example.com"), "some-mac.example.com");
    }
}
