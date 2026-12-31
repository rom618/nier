use super::*;
use crate::cli::mac::service::PREFIX;
use crate::cli::setup_args::Options;
use crate::services::procs::ProcInfo;
use std::sync::Mutex;

struct NoProcs;

impl ProcessLister for NoProcs {
    fn processes(&self) -> Vec<ProcInfo> {
        Vec::new()
    }
    fn tmux_sessions(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Written by a child: a program this process holds open for writing cannot be run.
fn program(at: &Path, body: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let written = std::process::Command::new("sh").args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$2\" > \"$1\" && chmod 755 \"$1\"", "_"]).arg(at).arg(body).status().unwrap();
    assert!(written.success());
}

const LAUNCHCTL: &str = r#"d=${0%/*}
case $1 in
print) test -e "$d/loaded.${2##*/}" || exit 113; printf 'state = running\npid = 42\n' ;;
bootstrap) f=${3##*/}; : > "$d/loaded.${f%.plist}" ;;
bootout) rm "$d/loaded.${2##*/}" ;;
esac"#;

/// `claude mcp`, keeping the command of the server `nier` in a file.
const CLAUDE: &str = r#"f="$HOME_OF_TEST/mcp"
case "$1 $2" in
"mcp get") test -f "$f" || exit 1; echo "  Command: $(cat "$f")" ;;
"mcp add") printf %s "$7" > "$f" ;;
"mcp remove") rm "$f" ;;
esac"#;

struct Machine {
    dir: tempfile::TempDir,
    said: Mutex<Vec<String>>,
    launchctl: PathBuf,
}

impl Machine {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let (home, release, launchctl) = (root.join("home"), root.join("release"), root.join("launchd/launchctl"));
        std::fs::create_dir_all(release.join("Nier.app/Contents/MacOS")).unwrap();
        std::fs::write(release.join("nier"), "the server").unwrap();
        std::fs::write(release.join("BUILD"), "b1\n").unwrap();
        std::fs::write(release.join("Nier.app/Contents/MacOS/nier-client"), "the window").unwrap();
        std::fs::write(release.join("Nier.app/Contents/Info.plist"), "<string>app.nier.client</string>").unwrap();
        std::fs::create_dir_all(launchctl.parent().unwrap()).unwrap();
        std::fs::write(&launchctl, LAUNCHCTL).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/api/health", axum::routing::get(|| async { axum::Json(serde_json::json!({"build": "b1"})) }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        std::fs::create_dir_all(home.join(".config/nier")).unwrap();
        std::fs::write(env::file(&home), format!("NIER_HTTP={address}\nHOME_OF_TEST={}\n", home.display())).unwrap();
        Self { dir, said: Mutex::default(), launchctl }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("root/home")
    }

    fn with_tools(&self) -> &Self {
        program(&self.home().join(".local/bin/claude"), &format!("HOME_OF_TEST='{}'\n{CLAUDE}", self.home().display()));
        program(&self.home().join(".pi/agent/bin/tmux"), "exit 1");
        self
    }

    fn places(&self) -> Places {
        let launchd = Launchd { launchctl: vec!["/bin/sh".into(), self.launchctl.clone().into()], domain: "gui/501".into(), prefix: PREFIX.into(), agents: self.home().join("Library/LaunchAgents") };
        Places::new(self.home(), "/usr/bin".into(), launchd, Box::new(NoProcs)).unwrap()
    }

    fn options(&self, words: &str) -> Options {
        let from = self.dir.path().join("root/release").display().to_string();
        let mut args = vec!["install".to_string(), "--from".into(), from];
        args.extend(words.split_whitespace().map(String::from));
        let Ok(crate::cli::setup_args::Command::Install(options)) = crate::cli::setup_args::parse(&args) else { panic!("{args:?}") };
        options
    }

    async fn install(&self, words: &str) -> Vec<String> {
        install(&mut self.places(), &self.options(words), &|line| self.said.lock().unwrap().push(line.to_string())).await.unwrap();
        std::mem::take(&mut *self.said.lock().unwrap())
    }

    async fn uninstall(&self, purge: bool) -> Vec<String> {
        uninstall(&self.places(), purge, &|line| self.said.lock().unwrap().push(line.to_string())).await.unwrap();
        std::mem::take(&mut *self.said.lock().unwrap())
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.home().join(file)).unwrap_or_default()
    }

    fn is_there(&self, file: &str) -> bool {
        self.home().join(file).symlink_metadata().is_ok()
    }
}

#[tokio::test]
async fn a_first_install_puts_everything_in_place_and_a_second_changes_nothing() {
    let m = Machine::new().await;
    let said = m.with_tools().install("").await;
    assert!(said.contains(&"health: Nier answers, build b1".to_string()), "{said:?}");
    assert_eq!(m.read(".local/lib/nier/current/nier"), "the server");
    assert_eq!(std::fs::read_link(m.home().join(".local/bin/nier")).unwrap(), m.home().join(".local/lib/nier/current/nier"));
    assert_eq!(m.read("Applications/Nier.app/Contents/MacOS/nier-client"), "the window");
    assert!(m.read(".config/nier/nier.env").ends_with(&format!("NIER_UPDATE_URL={FEED_URL}\n")));
    for agent in ["server", "tmux", "update"] {
        assert!(m.is_there(&format!("Library/LaunchAgents/app.nier.{agent}.plist")), "{agent}");
        assert!(m.launchctl.with_file_name(format!("loaded.app.nier.{agent}")).exists(), "{agent}");
    }
    assert_eq!(m.read("mcp"), m.home().join(".local/lib/nier/current/nier").display().to_string());
    assert!(m.read(".claude.json").contains(".local/share/nier/topics"));
    let again = m.install("").await;
    assert_eq!(again, ["nothing to change", "note: installed: release b1 (nier update apply changes versions)", "note: missing: ~/.local/bin on your PATH"]);
}

#[tokio::test]
async fn a_dry_run_says_what_it_would_do_and_writes_nothing() {
    let m = Machine::new().await;
    let settings = m.read(".config/nier/nier.env");
    let said = m.with_tools().install("--dry-run").await;
    assert!(said.iter().any(|l| l.starts_with("would: install release b1")) && said.contains(&"would: start Nier".to_string()), "{said:?}");
    assert_eq!(said.last().unwrap(), "dry run, nothing changed");
    assert!(!m.is_there(".local/lib/nier") && !m.is_there("Applications") && !m.is_there("Library") && !m.is_there(".claude.json"));
    assert_eq!(m.read(".config/nier/nier.env"), settings);
}

#[tokio::test]
async fn what_is_missing_is_said_in_one_line_and_no_terminal_agent_is_written() {
    let m = Machine::new().await;
    let said = m.install("--no-desktop").await;
    let missing = said.iter().find(|l| l.starts_with("note: missing: ")).unwrap();
    // A machine that runs the tests may have tmux or claude in its system folders.
    assert!(missing.contains("~/.local/bin on your PATH"), "{missing}");
    assert!(!m.is_there("Applications/Nier.app"));
}

#[tokio::test]
async fn what_is_not_niers_is_left_alone() {
    let m = Machine::new().await;
    std::fs::create_dir_all(m.home().join("Applications/Nier.app/Contents")).unwrap();
    std::fs::create_dir_all(m.home().join(".local/bin")).unwrap();
    std::fs::write(m.home().join(".local/bin/nier"), "mine").unwrap();
    let said = m.with_tools().install("").await;
    assert!(said.iter().any(|l| l == "note: ~/.local/bin/nier is not Nier's: left as is"), "{said:?}");
    assert!(said.iter().any(|l| l == "note: ~/Applications/Nier.app is not Nier's: left as is"), "{said:?}");
    m.uninstall(false).await;
    assert_eq!(m.read(".local/bin/nier"), "mine");
    assert!(m.is_there("Applications/Nier.app"));
}

#[tokio::test]
async fn uninstall_keeps_the_data_and_purge_removes_it() {
    let m = Machine::new().await;
    m.with_tools().install("").await;
    std::fs::create_dir_all(m.home().join("Library/WebKit/app.nier.client")).unwrap();
    m.uninstall(false).await;
    for gone in [".local/lib/nier", ".local/bin/nier", "Applications/Nier.app", "Library/LaunchAgents/app.nier.server.plist", "mcp"] {
        assert!(!m.is_there(gone), "{gone}");
    }
    assert!(!m.launchctl.with_file_name("loaded.app.nier.server").exists());
    assert!(m.is_there(".config/nier/nier.env") && m.is_there(".local/share/nier/topics") && m.is_there("Library/WebKit/app.nier.client"));
    let said = m.uninstall(true).await;
    assert_eq!(said.last().unwrap(), "uninstalled, with your data");
    assert!(!m.is_there(".config/nier") && !m.is_there(".local/share/nier") && !m.is_there("Library/WebKit/app.nier.client"));
}
