use std::collections::HashMap;
#[cfg(not(windows))]
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod procfs;
#[cfg(target_os = "linux")]
pub use procfs::holders;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::holders;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::holders;

const CARGO_COMMS: [&str; 4] = ["rustc", "rustdoc", "clippy-driver", "rust-analyzer"];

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

#[cfg(not(windows))]
const TARGET_DIR_KEYS: [&str; 3] = ["CARGO_TARGET_DIR=", "CARGO_BUILD_TARGET_DIR=", "build.target-dir="];

#[cfg(not(windows))]
fn arg_names(arg: &str, path: &str) -> bool {
    arg.match_indices(path).any(|(i, _)| arg[i + path.len()..].chars().next().is_none_or(|c| c == '/'))
}

#[cfg(not(windows))]
fn option<'a>(args: &'a [String], i: usize, name: &str) -> Option<&'a str> {
    if args[i] == name { args.get(i + 1).map(String::as_str) } else { args[i].strip_prefix(name)?.strip_prefix('=') }
}

#[cfg(not(windows))]
fn resolve(value: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(value);
    let joined = if p.is_absolute() { p.to_path_buf() } else { cwd?.join(p) };
    Some(crate::platform::dirs::canonical(&joined).unwrap_or(joined))
}

#[cfg(not(windows))]
struct Scan<'a> {
    scope: &'a Path,
    paths: &'a [PathBuf],
    hits: HashMap<usize, How>,
}

#[cfg(not(windows))]
impl Scan<'_> {
    fn hit(&mut self, i: usize, how: How) {
        let slot = self.hits.entry(i).or_insert(how);
        *slot = (*slot).min(how);
    }

    /// A build run for `at` writes into the `target` of its folder or of one above, often with no file open there.
    fn project(&mut self, at: &Path, how: How) {
        let builds_into = |p: &Path| p.file_name().is_some_and(|n| n == "target") && p.parent().is_some_and(|project| at.starts_with(project));
        let matched: Vec<usize> = self.paths.iter().enumerate().filter(|(_, p)| builds_into(p)).map(|(i, _)| i).collect();
        for i in matched {
            self.hit(i, how);
        }
    }

    fn link(&mut self, link: &Path, how: How) {
        if !link.starts_with(self.scope) {
            return;
        }
        let matched: Vec<usize> = self.paths.iter().enumerate().filter(|(_, p)| link.starts_with(p)).map(|(i, _)| i).collect();
        for i in matched {
            self.hit(i, how);
        }
    }

    /// What a tool of the cargo family says it builds into.
    fn cargo(&mut self, comm: &str, cwd: Option<&Path>, args: &[String], env: &[String]) {
        if let Some(c) = cwd.filter(|_| comm != "rust-analyzer") {
            self.project(c, How::Cwd);
        }
        for (i, arg) in args.iter().enumerate() {
            let keyed = TARGET_DIR_KEYS.iter().find_map(|key| arg.split_once(key)).map(|(_, v)| v.trim_matches(['"', '\'']));
            if let Some(t) = option(args, i, "--target-dir").or(keyed).and_then(|v| resolve(v, cwd)) {
                self.link(&t, How::Arg);
            }
            if let Some(manifest) = option(args, i, "--manifest-path").and_then(|v| resolve(v, cwd)) {
                self.project(&manifest, How::Arg);
            }
            let paths = self.paths;
            for (idx, p) in paths.iter().enumerate() {
                if arg_names(arg, &p.to_string_lossy()) {
                    self.hit(idx, How::Arg);
                }
            }
        }
        for var in env {
            let value = var.strip_prefix("CARGO_TARGET_DIR=").or_else(|| var.strip_prefix("CARGO_BUILD_TARGET_DIR="));
            if let Some(t) = value.and_then(|v| resolve(v, cwd)) {
                self.link(&t, How::Env);
            }
        }
    }
}
