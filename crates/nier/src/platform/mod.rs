mod shared {
    use std::fs::File;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct FileId {
        pub volume: u64,
        pub file: u64,
    }

    #[derive(Clone, Debug)]
    pub struct Proc {
        pub pid: u32,
        pub comm: String,
        pub cwd: PathBuf,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    pub struct Usage {
        pub cpu_ms: Option<u64>,
        /// Highest sample of the memory without file cache.
        pub peak: Option<u64>,
        /// Highest memory as the system counts it.
        pub peak_full: Option<u64>,
        pub read: Option<u64>,
        pub written: Option<u64>,
    }

    pub struct ScriptRun<'a> {
        pub end: &'a Path,
        pub script: &'a Path,
        pub sudo: bool,
        pub pkexec: &'a str,
        pub cwd: Option<&'a Path>,
        pub log: &'a File,
    }
}

pub mod line_script;
pub mod temp_file;
pub mod term_wire;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(all(test, target_os = "linux"))]
#[path = "macos/parse.rs"]
mod macos_parse;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
compile_error!("no platform layer for this system");
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// The spelling in which two folders are compared: where they lead on Linux and macOS, as written on Windows. Stored and shown paths stay as written.
pub fn resolved(p: &std::path::Path) -> std::path::PathBuf {
    if cfg!(unix) { real_path(p) } else { p.to_path_buf() }
}

/// Whether `path` is `folder` or inside it, by whatever links each is reached.
pub fn within(path: &std::path::Path, folder: &std::path::Path) -> bool {
    resolved(path).starts_with(resolved(folder))
}

/// `p` as written and, when a link leads elsewhere, where it leads: a rule or a text match may meet either.
pub fn spellings(p: &std::path::Path) -> Vec<std::path::PathBuf> {
    let real = resolved(p);
    if real.as_os_str() == p.as_os_str() { vec![real] } else { vec![p.to_path_buf(), real] }
}

/// `p` as the system and git write it: links resolved for as much of it as is there, so that a path moved away still compares.
pub fn real_path(p: &std::path::Path) -> std::path::PathBuf {
    // The root is never a link, and Windows would give it a drive letter.
    for above in p.ancestors().filter(|a| a.parent().is_some()) {
        if let Ok(found) = dirs::canonical(above) {
            return p.strip_prefix(above).ok().filter(|rest| !rest.as_os_str().is_empty()).map_or_else(|| found.clone(), |rest| found.join(rest));
        }
    }
    p.to_path_buf()
}

/// `p` with its links read one by one: a link to a disk that is not there still says where it goes.
pub fn link_targets(p: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    if !cfg!(unix) {
        return p.to_path_buf();
    }
    let parts = |p: &std::path::Path| p.components().rev().map(|c| c.as_os_str().to_os_string()).collect::<Vec<_>>();
    let (mut out, mut rest, mut links) = (std::path::PathBuf::new(), parts(p), 0);
    while let Some(part) = rest.pop() {
        if part == Component::ParentDir.as_os_str() {
            out.pop();
            continue;
        }
        out.push(part);
        // As many links as the system itself follows before it calls it a loop.
        if links < 40 && let Ok(target) = std::fs::read_link(&out) {
            links += 1;
            out.pop();
            rest.extend(parts(&target));
        }
    }
    out
}
