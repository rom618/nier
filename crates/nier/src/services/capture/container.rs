//! The container made for one capture: its command line, its start and its removal. It opens no port.
use super::guard::Guard;
use super::pipe::Pipe;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStderr, Command};

/// Microsoft's Playwright v1.65.2-noble, both Linux chips.
pub const IMAGE: &str = "mcr.microsoft.com/playwright@sha256:d25b33f3d4d72b7cdc149823ebe8ced8df5d9cd2ceb543cfc92e1bfac071d2e5";
pub const LABEL: &str = "nier.capture";
/// Its folder number goes with the image above.
const BROWSER: &str = "/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell";
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const LAST_LINES: usize = 5;

pub struct Launch {
    pub program: String,
    pub image: String,
    pub instance: String,
    pub profile: PathBuf,
}

/// Names this Nier on its containers, so that it never removes another one's.
pub fn instance(db_path: &Path) -> String {
    hex::encode(&Sha256::digest(db_path.to_string_lossy().as_bytes())[..6])
}

/// Playwright's seccomp profile: with it the browser keeps its own sandbox.
pub fn profile() -> PathBuf {
    let exe = std::env::current_exe().ok().and_then(|p| crate::platform::dirs::canonical(&p).ok());
    crate::config::resolve_mods_dir(exe.as_deref(), &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods")).join("capture/seccomp.json")
}

pub fn run_args(launch: &Launch, name: &str, guard: &Guard) -> Vec<String> {
    let label = format!("{LABEL}={}", launch.instance);
    let seccomp = format!("seccomp={}", launch.profile.display());
    let browser = format!("exec timeout 60 {BROWSER} --headless --remote-debugging-pipe --user-data-dir=/tmp/p --no-first-run --disable-background-networking --hide-scrollbars {} about:blank 3<&0 4>&1 </dev/null 1>&2", guard.flags());
    [
        "run", "-i", "--rm", "--init", "--pull", "never", "--name", name, "--label", &label,
        "--network", "host", "--user", "pwuser", "--cap-drop", "ALL", "--cap-add", "SYS_CHROOT",
        "--security-opt", "no-new-privileges", "--security-opt", &seccomp,
        "--read-only", "--tmpfs", "/tmp:size=256m,mode=1777", "--shm-size", "256m",
        "--memory", "1g", "--memory-swap", "1g", "--cpus", "2", "--pids-limit", "300",
        &launch.image, "bash", "-c", &browser,
    ]
    .map(str::to_string)
    .to_vec()
}

#[derive(Default)]
struct Said {
    first: Option<String>,
    last: VecDeque<String>,
}

/// How the container ended, with what it wrote on its error output.
pub struct Ended {
    pub code: Option<i32>,
    pub first: String,
    pub last: String,
}

pub struct Container {
    pub pipe: Pipe,
    pub name: String,
    pub program: String,
    /// No container without it: it is the browser's proxy.
    pub guard: Guard,
    child: Child,
    said: Arc<Mutex<Said>>,
    drain: tokio::task::JoinHandle<()>,
}

async fn keep(errors: ChildStderr, said: Arc<Mutex<Said>>) {
    let mut lines = BufReader::new(errors).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(mut said) = said.lock() else { return };
        said.first.get_or_insert_with(|| line.clone());
        said.last.push_back(line);
        if said.last.len() > LAST_LINES {
            said.last.pop_front();
        }
    }
}

impl Container {
    pub fn start(launch: &Launch) -> std::io::Result<Self> {
        let name = format!("nier-capture-{}", &crate::services::auth::random_token()[..16]);
        let guard = Guard::start()?;
        let mut child = Command::new(&launch.program).args(run_args(launch, &name, &guard)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
        let (Some(input), Some(output), Some(errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err(std::io::Error::other("the container program gave no pipes"));
        };
        let said = Arc::new(Mutex::new(Said::default()));
        let drain = tokio::spawn(keep(errors, said.clone()));
        Ok(Self { pipe: Pipe::new(output, input), name, program: launch.program.clone(), guard, child, said, drain })
    }

    /// Closes the browser's input, which ends it; `--rm` then removes the container.
    pub async fn end(mut self) -> Ended {
        drop(self.pipe);
        let status = match tokio::time::timeout(CLOSE_WAIT, self.child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                remove(&self.program, &self.name).await;
                let _ = self.child.kill().await;
                None
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(1), self.drain).await;
        let (first, last) = match self.said.lock() {
            Ok(said) => (said.first.clone().unwrap_or_default(), said.last.back().cloned().unwrap_or_default()),
            Err(_) => Default::default(),
        };
        Ended { code: status.and_then(|s| s.code()), first, last }
    }
}

pub async fn remove(program: &str, name: &str) {
    let run = Command::new(program).args(["rm", "-f", name]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).status();
    if !matches!(tokio::time::timeout(CLOSE_WAIT, run).await, Ok(Ok(status)) if status.success()) {
        tracing::warn!(name, "a capture container could not be removed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Launch {
        Launch { program: "docker".into(), image: IMAGE.into(), instance: "abc123".into(), profile: "/m/seccomp.json".into() }
    }

    #[tokio::test]
    async fn the_command_keeps_the_sandbox_and_gives_no_folder_port_or_variable() {
        let args = run_args(&launch(), "nier-capture-1", &Guard::start().unwrap());
        for banned in ["-v", "--volume", "--mount", "-p", "--publish", "-e", "--env", "--privileged", "--ipc"] {
            assert!(!args.iter().any(|a| a == banned), "{banned}");
        }
        assert!(!args.join(" ").contains("--no-sandbox"));
        let after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
        assert_eq!(after("--pull").as_deref(), Some("never"));
        assert_eq!(after("--label").as_deref(), Some("nier.capture=abc123"));
        assert_eq!(after("--memory").as_deref(), Some("1g"));
        assert_eq!(after("--security-opt").as_deref(), Some("no-new-privileges"));
        assert!(args.iter().any(|a| a == "seccomp=/m/seccomp.json") && args.iter().any(|a| a == IMAGE));
        assert!(args.last().is_some_and(|c| c.starts_with("exec timeout 60 ") && c.contains("--remote-debugging-pipe")));
    }

    #[test]
    fn each_nier_has_its_own_label_and_the_profile_ships_with_the_mods() {
        assert_eq!(instance(Path::new("/a/nier.db")), instance(Path::new("/a/nier.db")));
        assert_ne!(instance(Path::new("/a/nier.db")), instance(Path::new("/b/nier.db")));
        assert_eq!(instance(Path::new("/a/nier.db")).len(), 12);
        assert!(profile().is_file(), "{}", profile().display());
    }
}
