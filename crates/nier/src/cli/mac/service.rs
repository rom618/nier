//! `nier service` on a Mac: the words of `systemctl`, obeyed by launchd.

use super::env;
use crate::cli::logs::Logs;
use crate::cli::service_words::{Verb, health_at};
use crate::platform::dirs;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub const PREFIX: &str = "app.nier";
const UNLOAD_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Server,
    Tmux,
    Update,
}

impl Agent {
    fn name(self) -> &'static str {
        match self {
            Agent::Server => "server",
            Agent::Tmux => "tmux",
            Agent::Update => "update",
        }
    }

    fn template(self) -> &'static str {
        match self {
            Agent::Server => include_str!("../../../../../deploy/macos/server.plist"),
            Agent::Tmux => include_str!("../../../../../deploy/macos/tmux.plist"),
            Agent::Update => include_str!("../../../../../deploy/macos/update.plist"),
        }
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The property list of an agent, ready to be written in `Library/LaunchAgents`.
pub fn plist(agent: Agent, prefix: &str, nier: &Path, home: &Path, tmux: &Path) -> String {
    let text = |p: &Path| xml(&p.to_string_lossy());
    agent.template().replace("@PREFIX@", &xml(prefix)).replace("@NIER@", &text(nier)).replace("@TMUX@", &text(tmux)).replace("@PATH@", &xml(&env::path(home))).replace("@HOME@", &text(home))
}

/// The first `name = value` of what `launchctl print` shows.
fn field<'a>(printed: &'a str, name: &str) -> Option<&'a str> {
    printed.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix(" = "))
}

pub struct Launchd {
    /// The command that stands for `launchctl`, with its first arguments.
    pub launchctl: Vec<OsString>,
    pub domain: String,
    pub prefix: String,
    pub agents: PathBuf,
}

impl Launchd {
    /// The agents of this user's graphic session.
    #[cfg(target_os = "macos")]
    pub fn of_user(home: &Path) -> Self {
        // SAFETY: asking for the user of this process has no precondition.
        let domain = format!("gui/{}", unsafe { libc::getuid() });
        Self { launchctl: vec!["/bin/launchctl".into()], domain, prefix: PREFIX.into(), agents: home.join("Library/LaunchAgents") }
    }

    fn label(&self, agent: Agent) -> String {
        format!("{}.{}", self.prefix, agent.name())
    }

    pub fn file(&self, agent: Agent) -> PathBuf {
        self.agents.join(format!("{}.plist", self.label(agent)))
    }

    fn target(&self, agent: Agent) -> String {
        format!("{}/{}", self.domain, self.label(agent))
    }

    fn call(&self, args: &[&str]) -> anyhow::Result<Output> {
        let (program, first) = self.launchctl.split_first().ok_or_else(|| anyhow::anyhow!("no launchctl"))?;
        Command::new(program).args(first).args(args).stdin(Stdio::null()).output().map_err(|e| anyhow::anyhow!("cannot run launchctl: {e}"))
    }

    fn done(&self, args: &[&str]) -> anyhow::Result<()> {
        let out = self.call(args)?;
        if !out.status.success() {
            anyhow::bail!("launchctl {} failed: {}: {}", args.join(" "), out.status, String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    /// What `launchctl print` says of a loaded agent, `None` when launchd does not have it.
    fn printed(&self, agent: Agent) -> anyhow::Result<Option<String>> {
        let out = self.call(&["print", &self.target(agent)])?;
        Ok(out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    /// The state and the PID of a loaded agent.
    pub fn state(&self, agent: Agent) -> anyhow::Result<Option<(String, Option<u32>)>> {
        Ok(self.printed(agent)?.map(|text| (field(&text, "state").unwrap_or("unknown").to_string(), field(&text, "pid").and_then(|p| p.parse().ok()))))
    }

    /// Loads an agent that launchd does not have; true when it was loaded now.
    pub fn load(&self, agent: Agent) -> anyhow::Result<bool> {
        if self.printed(agent)?.is_some() {
            return Ok(false);
        }
        self.done(&["bootstrap", &self.domain, &self.file(agent).to_string_lossy()])?;
        Ok(true)
    }

    pub fn start(&self, agent: Agent) -> anyhow::Result<()> {
        // Loading starts an agent that runs at load; the update does not.
        if self.load(agent)? && agent != Agent::Update {
            return Ok(());
        }
        self.done(&["kickstart", &self.target(agent)])
    }

    pub fn restart(&self, agent: Agent) -> anyhow::Result<()> {
        if self.load(agent)? {
            return Ok(());
        }
        self.done(&["kickstart", "-k", &self.target(agent)])
    }

    pub fn stop(&self, agent: Agent) -> anyhow::Result<()> {
        if self.printed(agent)?.is_none() {
            return Ok(());
        }
        self.done(&["bootout", &self.target(agent)])?;
        // `bootout` returns before the agent has ended.
        let deadline = Instant::now() + UNLOAD_WAIT;
        while self.printed(agent)?.is_some() {
            if Instant::now() >= deadline {
                anyhow::bail!("{} did not end", self.label(agent));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    async fn status(&self, home: &Path) -> anyhow::Result<()> {
        let Some((state, pid)) = self.state(Agent::Server)? else { anyhow::bail!("nier is stopped: launchd does not run it") };
        let Some(pid) = pid else { anyhow::bail!("nier is {state}") };
        println!("nier: {state} (pid {pid})");
        let env = env::build(home, std::env::vars_os(), &env::read_settings(home)?);
        health_at(&env.text("NIER_HTTP").unwrap_or_default()).await?;
        println!("health: ok");
        Ok(())
    }

    pub async fn obey(&self, home: &Path, verb: Verb) -> anyhow::Result<()> {
        match verb {
            Verb::Start => self.start(Agent::Server),
            Verb::Stop | Verb::Quit => self.stop(Agent::Server),
            Verb::Restart => self.restart(Agent::Server),
            // launchd reads a property list when it loads it.
            Verb::DaemonReload => Ok(()),
            Verb::Update => self.start(Agent::Update),
            Verb::Status => self.status(home).await,
        }
    }
}

/// Becomes `nier <args>` of the release, with the server's environment and its log. Returns only when it cannot.
fn become_nier(home: &Path, args: &[&str], log: &str) -> anyhow::Error {
    let logs = Logs::new(home);
    logs.turn(log);
    let out = logs.open(log);
    let run = || -> anyhow::Result<std::convert::Infallible> {
        let env = env::build(home, std::env::vars_os(), &env::read_settings(home)?);
        if let Some(mut file) = out.as_ref() {
            for line in &env.ignored {
                writeln!(file, "nier.env line {line} ignored")?;
            }
        }
        // The program of the release itself, not through the link: it looks for its files beside it.
        let program = dirs::canonical(&std::env::current_exe()?)?;
        let err = out.as_ref().and_then(|f| f.try_clone().ok());
        let mut command = Command::new(&program);
        command.args(args).current_dir(home).env_clear().envs(&env.vars);
        command.stdin(Stdio::null()).stdout(out.as_ref().and_then(|f| f.try_clone().ok()).map_or_else(Stdio::null, Stdio::from)).stderr(err.map_or_else(Stdio::null, Stdio::from));
        Err(anyhow::anyhow!("cannot start {}: {}", program.display(), command.exec()))
    };
    match run() {
        Ok(never) => match never {},
        Err(e) => {
            if let Some(mut file) = out.as_ref() {
                let _ = writeln!(file, "{e:#}");
            }
            e
        }
    }
}

#[cfg(target_os = "macos")]
pub async fn run() -> anyhow::Result<()> {
    use crate::cli::service_words::{USAGE, parse};
    let args: Vec<String> = std::env::args().skip(2).collect();
    let home = dirs::home_opt().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        // The words of the property lists.
        ["run", "server"] => Err(become_nier(&home, &["serve"], "serve")),
        ["run", "update"] => Err(become_nier(&home, &["update", "apply"], "update")),
        _ => {
            let verb = parse(&args).map_err(|_| anyhow::anyhow!(USAGE))?;
            Launchd::of_user(&home).obey(&home, verb).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `launchctl` that keeps the loaded agents as files and notes what it is told.
    const FAKE: &str = r#"d=${0%/*}; echo "$*" >> "$d/calls"
case $1 in
print) test -e "$d/loaded.${2##*/}" || exit 113; printf '\tstate = running\n\tpid = 42\n\tstate = active\n' ;;
bootstrap) f=${3##*/}; : > "$d/loaded.${f%.plist}" ;;
bootout) rm "$d/loaded.${2##*/}" ;;
esac"#;

    fn fake(dir: &Path) -> Launchd {
        let script = dir.join("launchctl");
        std::fs::write(&script, FAKE).unwrap();
        Launchd { launchctl: vec!["/bin/sh".into(), script.into()], domain: "gui/501".into(), prefix: PREFIX.into(), agents: "/Users/a/Library/LaunchAgents".into() }
    }

    async fn told(verbs: &[Verb]) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let launchd = fake(dir.path());
        for verb in verbs {
            launchd.obey(dir.path(), *verb).await.unwrap();
        }
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();
        calls.lines().filter(|l| !l.starts_with("print ")).map(str::to_string).collect()
    }

    #[tokio::test]
    async fn an_agent_is_loaded_when_it_is_not_and_kicked_when_it_is() {
        let load = "bootstrap gui/501 /Users/a/Library/LaunchAgents/app.nier.server.plist";
        let server = "gui/501/app.nier.server";
        assert_eq!(told(&[Verb::Start]).await, [load]);
        assert_eq!(told(&[Verb::Restart]).await, [load]);
        assert_eq!(told(&[Verb::Start, Verb::Start, Verb::Restart]).await, [load.to_string(), format!("kickstart {server}"), format!("kickstart -k {server}")]);
        assert_eq!(told(&[Verb::Start, Verb::Stop, Verb::Start]).await, [load.to_string(), format!("bootout {server}"), load.to_string()]);
        assert!(told(&[Verb::Stop, Verb::Quit, Verb::DaemonReload]).await.is_empty());
        assert_eq!(told(&[Verb::Update]).await, ["bootstrap gui/501 /Users/a/Library/LaunchAgents/app.nier.update.plist", "kickstart gui/501/app.nier.update"]);
    }

    #[test]
    fn the_state_and_pid_are_the_first_that_launchctl_prints() {
        let dir = tempfile::tempdir().unwrap();
        let launchd = fake(dir.path());
        assert_eq!(launchd.state(Agent::Server).unwrap(), None);
        launchd.start(Agent::Server).unwrap();
        assert_eq!(launchd.state(Agent::Server).unwrap(), Some(("running".into(), Some(42))));
    }

    #[test]
    fn a_launchctl_that_fails_or_is_missing_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut launchd = fake(dir.path());
        launchd.launchctl = vec!["false".into()];
        assert!(launchd.start(Agent::Server).unwrap_err().to_string().starts_with("launchctl bootstrap "));
        launchd.launchctl = vec!["/nonexistent/launchctl".into()];
        assert!(launchd.stop(Agent::Server).is_err());
    }

    #[test]
    fn a_nier_env_that_cannot_be_read_stops_the_start_and_is_in_the_log() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(env::file(home.path())).unwrap();
        let error = become_nier(home.path(), &["serve"], "serve").to_string();
        assert!(error.starts_with("cannot read "), "{error}");
        let log = std::fs::read_to_string(home.path().join(".local/state/nier/logs/serve.log")).unwrap();
        assert!(log.starts_with("cannot read "), "{log}");
    }

    #[test]
    fn each_property_list_is_filled_with_escaped_paths() {
        for agent in [Agent::Server, Agent::Tmux, Agent::Update] {
            let text = plist(agent, PREFIX, Path::new("/Users/a & <b>/nier"), Path::new("/Users/a & <b>"), Path::new("/opt/homebrew/bin/tmux"));
            assert!(text.contains(&format!("<string>app.nier.{}</string>", agent.name())), "{text}");
            assert!(text.contains("<string>/Users/a &amp; &lt;b&gt;</string>"), "{text}");
            assert!(!text.contains('@') && !text.contains(" & "), "{text}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn each_property_list_is_one_that_macos_reads() {
        let dir = tempfile::tempdir().unwrap();
        for agent in [Agent::Server, Agent::Tmux, Agent::Update] {
            let file = dir.path().join(format!("{}.plist", agent.name()));
            std::fs::write(&file, plist(agent, PREFIX, Path::new("/Users/a & <b>/nier"), Path::new("/Users/a & <b>"), Path::new("/opt/homebrew/bin/tmux"))).unwrap();
            assert!(Command::new("/usr/bin/plutil").arg("-lint").arg(&file).status().unwrap().success());
        }
    }
}
