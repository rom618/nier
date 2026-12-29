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

    pub struct ScriptRun<'a> {
        pub end: &'a Path,
        pub script: &'a Path,
        pub sudo: bool,
        pub pkexec: &'a str,
        pub cwd: Option<&'a Path>,
        pub log: &'a File,
    }
}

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
