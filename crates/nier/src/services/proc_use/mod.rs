use std::collections::HashMap;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod procfs;
#[cfg(target_os = "linux")]
pub use procfs::holders;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::holders;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::holders;

#[cfg(not(target_os = "macos"))]
const CARGO_COMMS: [&str; 4] = ["rustc", "rustdoc", "clippy-driver", "rust-analyzer"];

#[cfg(not(target_os = "macos"))]
fn is_cargo_family(comm: &str) -> bool {
    comm == "cargo" || comm.starts_with("cargo-") || CARGO_COMMS.contains(&comm)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    OpenFile,
    Cwd,
    Exe,
    Map,
    Arg,
    Env,
    #[cfg(windows)]
    Running,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::OpenFile => "open file",
            How::Cwd => "cwd",
            How::Exe => "program",
            How::Map => "mapped file",
            How::Arg => "arguments",
            How::Env => "CARGO_TARGET_DIR",
            #[cfg(windows)]
            How::Running => "running",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub comm: String,
    pub how: How,
}

impl Holder {
    /// Windows cannot always tell which process holds a folder: the number is then 0.
    pub fn who(&self) -> String {
        if self.pid == 0 { self.comm.clone() } else { format!("{} pid {}", self.comm, self.pid) }
    }

    pub fn reason(&self) -> String {
        format!("in use: {} ({})", self.who(), self.how.label())
    }
}

#[derive(Debug, Default)]
pub struct Holders {
    pub held: HashMap<PathBuf, Holder>,
    /// Processes of this user whose files could not be read: they count as using nothing.
    pub unreadable: usize,
}
