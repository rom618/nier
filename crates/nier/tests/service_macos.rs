//! The launchd agent of the server, with a home, a port and labels of this test only.
#![cfg(target_os = "macos")]

use nier::cli::mac::service::{Agent, Launchd, plist};
use nier::cli::service_words::health_at;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

struct Agents(Launchd);

impl Drop for Agents {
    fn drop(&mut self) {
        let _ = self.0.stop(Agent::Server);
        let _ = Command::new("tmux").args(["-L", "nier", "kill-server"]).env("TMUX_TMPDIR", self.0.agents.join("../../tmux")).output();
    }
}

fn loaded(domain: &str) -> bool {
    Command::new("/bin/launchctl").args(["print", domain]).output().unwrap().status.success()
}

/// The PID of the server once it answers, other than `before`.
async fn serving(agents: &Launchd, address: &str, before: Option<u32>) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let pid = agents.state(Agent::Server).unwrap().and_then(|(_, pid)| pid);
        if let Some(pid) = pid.filter(|p| Some(*p) != before)
            && health_at(address).await.is_ok()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no new server at {address}: {pid:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn the_agent_starts_restarts_comes_back_and_stops() {
    // A socket path has at most 104 bytes on a Mac, and the usual temporary folder takes most of them.
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    let home = dir.path().to_path_buf();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = format!("127.0.0.1:{port}");
    let (files, tmux): (PathBuf, PathBuf) = (home.join("Library/LaunchAgents"), home.join("tmux"));
    std::fs::create_dir_all(&files).unwrap();
    std::fs::create_dir_all(&tmux).unwrap();
    std::fs::create_dir_all(home.join(".config/nier")).unwrap();
    std::fs::write(home.join(".config/nier/nier.env"), format!("NIER_HTTP={address}\nTMUX_TMPDIR={}\n", tmux.display())).unwrap();
    // SAFETY: asking for the user of this process has no precondition.
    let uid = unsafe { libc::getuid() };
    let domain = if loaded(&format!("gui/{uid}")) { format!("gui/{uid}") } else { format!("user/{uid}") };
    let agents = Agents(Launchd { launchctl: vec!["/bin/launchctl".into()], domain: domain.clone(), prefix: format!("app.nier.test{}", std::process::id()), agents: files });
    let launchd = &agents.0;
    let text = plist(Agent::Server, &launchd.prefix, Path::new(env!("CARGO_BIN_EXE_nier")), &home, Path::new("tmux"));
    std::fs::write(launchd.file(Agent::Server), text).unwrap();

    launchd.start(Agent::Server).unwrap();
    let first = serving(launchd, &address, None).await;
    launchd.restart(Agent::Server).unwrap();
    let second = serving(launchd, &address, Some(first)).await;
    assert!(Command::new("kill").args(["-9", &second.to_string()]).status().unwrap().success());
    serving(launchd, &address, Some(second)).await;
    launchd.stop(Agent::Server).unwrap();
    assert_eq!(launchd.state(Agent::Server).unwrap(), None);
    std::net::TcpListener::bind(&address).expect("the port is free once stopped");
    println!("proved: M7 in {domain}: the service starts, answers, restarts, comes back after kill -9 and stops");
}
