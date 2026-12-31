//! `nier setup` on a Mac with the real launchd and server, in a home, a port and labels of this test only.
#![cfg(target_os = "macos")]

use nier::cli::mac::service::{Agent, Launchd};
use nier::cli::mac::setup::{Places, install, uninstall};
use nier::cli::setup_args::{Command as Setup, parse};
use nier::platform::files;
use nier::services::procs::ProcFs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

struct Machine {
    dir: tempfile::TempDir,
    launchd: (String, String),
}

impl Machine {
    fn launchd(&self) -> Launchd {
        let (domain, prefix) = self.launchd.clone();
        Launchd { launchctl: vec!["/bin/launchctl".into()], domain, prefix, agents: self.home().join("Library/LaunchAgents") }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn places(&self) -> Places {
        Places::new(self.home(), String::new(), self.launchd(), Box::new(ProcFs)).unwrap()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        for agent in [Agent::Server, Agent::Update, Agent::Tmux] {
            let _ = self.launchd().stop(agent);
        }
    }
}

#[tokio::test]
async fn install_answers_a_second_run_changes_nothing_and_uninstall_keeps_the_data() {
    // A socket path has at most 104 bytes on a Mac, and the usual temporary folder takes most of them.
    let dir = tempfile::tempdir_in("/private/tmp").unwrap();
    // SAFETY: asking for the user of this process has no precondition.
    let uid = unsafe { libc::getuid() };
    let gui = Command::new("/bin/launchctl").args(["print", &format!("gui/{uid}")]).output().unwrap().status.success();
    let domain = format!("{}/{uid}", if gui { "gui" } else { "user" });
    let machine = Machine { dir, launchd: (domain, format!("app.nier.setup{}", std::process::id())) };
    let (root, home) = (machine.dir.path(), machine.home());
    let (release, tools) = (root.join("release"), root.join("tools"));
    std::fs::create_dir_all(release.join("Nier.app/Contents/MacOS")).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::create_dir_all(home.join(".config/nier")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_nier"), release.join("nier")).unwrap();
    std::fs::write(release.join("BUILD"), nier::BUILD_ID).unwrap();
    std::fs::write(release.join("Nier.app/Contents/MacOS/nier-client"), "stands for the window").unwrap();
    std::fs::write(release.join("Nier.app/Contents/Info.plist"), "<string>app.nier.client</string>").unwrap();
    // The server is given no tmux and no Claude Code of this machine.
    std::fs::write(tools.join("tmux"), "#!/bin/sh\nexit 1\n").unwrap();
    files::set_executable(&tools.join("tmux")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::write(home.join(".config/nier/nier.env"), format!("NIER_HTTP=127.0.0.1:{port}\nPATH={}:/usr/bin:/bin\nNIER_CLAUDE_BIN=/nonexistent\n", tools.display())).unwrap();

    let said = Mutex::new(Vec::new());
    let say = |line: &str| said.lock().unwrap().push(line.to_string());
    let args: Vec<String> = ["install", "--from", release.to_str().unwrap(), "--update-url", "off"].map(String::from).to_vec();
    let Ok(Setup::Install(options)) = parse(&args) else { panic!("{args:?}") };
    install(&mut machine.places(), &options, &say).await.unwrap();
    assert!(said.lock().unwrap().contains(&format!("health: Nier answers, build {}", nier::BUILD_ID)), "{said:?}");
    said.lock().unwrap().clear();
    install(&mut machine.places(), &options, &say).await.unwrap();
    assert_eq!(said.lock().unwrap()[0], "nothing to change", "{said:?}");
    uninstall(&machine.places(), false, &say).await.unwrap();
    assert_eq!(machine.launchd().state(Agent::Server).unwrap(), None);
    assert!(!home.join(".local/lib/nier").exists() && !home.join("Applications/Nier.app").exists());
    assert!(home.join(".local/share/nier/nier.db").exists());
    println!("proved: 8 setup installs, answers, changes nothing the second time and uninstalls");
}
