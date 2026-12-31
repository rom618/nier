//! `nier setup install`: a list of actions, each planned only when its result is not there yet.

use super::{FEED_URL, Places};
use crate::cli::mac::env;
use crate::cli::mac::service::{Agent, plist};
use crate::cli::setup_args::Options;
use crate::cli::setup_common::{ANSWER_WAIT, SETTING, TRUST_VERIFY_WAIT, build_of, copy_release, health, mcp_command, output, own_updates};
use crate::platform::files;
use crate::services::migrate::trust;
use crate::services::procs::claude_processes;
use crate::services::update::programs::place_app;
use crate::services::{folder_trust, update};
use crate::cli::settings;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The release the files come from: the installed one, else the unpacked archive.
struct Release {
    dir: PathBuf,
    build: String,
    installed: bool,
}

impl Release {
    fn find(places: &Places, options: &Options) -> anyhow::Result<Self> {
        if places.nier().is_file() {
            let dir = places.current();
            return Ok(Self { build: build_of(&dir)?, dir, installed: true });
        }
        let dir = match &options.from {
            Some(dir) => std::path::absolute(dir)?,
            None => std::env::current_exe()?.parent().map(Path::to_path_buf).ok_or_else(|| anyhow::anyhow!("this program has no folder"))?,
        };
        if !dir.join("nier").is_file() {
            anyhow::bail!("{} holds no nier", dir.display());
        }
        Ok(Self { build: build_of(&dir)?, dir, installed: false })
    }

    /// Where the release is once installed.
    fn target(&self, places: &Places) -> PathBuf {
        places.lib().join("releases").join(&self.build)
    }
}

enum Action {
    Release,
    Current,
    Link,
    App,
    NoApp,
    Settings(String),
    Private,
    Trust,
    Agent(Agent, String),
    McpAdd(PathBuf),
    McpRemove(PathBuf),
}

impl Action {
    fn label(&self, places: &Places, release: &Release) -> String {
        let short = |p: PathBuf| places.short(&p);
        match self {
            Self::Release => format!("install release {} into {}", release.build, short(release.target(places))),
            Self::Current => format!("point {} at release {}", short(places.current()), release.build),
            Self::Link => format!("link {}", short(places.link())),
            Self::App => format!("put the application in {}", short(places.app())),
            Self::NoApp => format!("remove {}", short(places.app())),
            Self::Settings(_) => format!("add {SETTING} to {}", short(env::file(&places.home))),
            Self::Private => format!("make {} private", short(env::file(&places.home))),
            Self::Trust => format!("trust the topics, scratch and repos folders in {}", short(places.claude_json())),
            Self::Agent(agent, _) => format!("write {}", short(places.launchd.file(*agent))),
            Self::McpAdd(_) => "register nier in your Claude Code (user scope)".into(),
            Self::McpRemove(_) => "remove nier from your Claude Code (user scope)".into(),
        }
    }

    async fn apply(&self, places: &mut Places, release: &Release) -> anyhow::Result<()> {
        match self {
            Self::Release => copy_release(&release.dir, &release.target(places), |from, to| std::fs::rename(from, to))?,
            // Relative, as the updater writes it.
            Self::Current => files::replace_dir_link(&Path::new("releases").join(&release.build), &places.current())?,
            Self::Link => files::replace_dir_link(&places.nier(), &with_parent(places.link())?)?,
            Self::App => place_app(&places.current().join("Nier.app"), &with_parent(places.app())?)?,
            Self::NoApp => std::fs::remove_dir_all(places.app())?,
            Self::Settings(url) => add_setting(places, url)?,
            Self::Private => files::restrict(&env::file(&places.home))?,
            Self::Trust => trust_folders(places)?,
            Self::Agent(agent, text) => {
                // launchd reads a property list only when it loads it.
                places.launchd.stop(*agent)?;
                std::fs::write(with_parent(places.launchd.file(*agent))?, text)?;
            }
            Self::McpAdd(claude) => {
                let nier = places.nier().to_string_lossy().into_owned();
                run_claude(claude, &["mcp", "add", "-s", "user", "nier", "--", &nier, "mcp"]).await?;
            }
            Self::McpRemove(claude) => run_claude(claude, &["mcp", "remove", "nier", "-s", "user"]).await?,
        }
        Ok(())
    }
}

fn with_parent(path: PathBuf) -> io::Result<PathBuf> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(path)
}

async fn run_claude(claude: &Path, args: &[&str]) -> anyhow::Result<()> {
    output(claude, args, None).await.map(drop).ok_or_else(|| anyhow::anyhow!("{} {} failed", claude.display(), args.join(" ")))
}

/// Every line already there stays; the file is private afterwards.
fn add_setting(places: &mut Places, url: &str) -> anyhow::Result<()> {
    let mut text = env::read_settings(&places.home)?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{SETTING}={url}\n"));
    files::write_private(&with_parent(env::file(&places.home))?, text.as_bytes())?;
    places.reload()
}

fn trust_folders(places: &Places) -> anyhow::Result<()> {
    let claude_json = places.claude_json();
    if claude_json.is_file() {
        trust::backup(&claude_json, time::OffsetDateTime::now_utc().unix_timestamp())?;
    }
    for folder in places.trusted_folders() {
        std::fs::create_dir_all(&folder)?;
        folder_trust::ensure(&claude_json, &folder.to_string_lossy(), false, TRUST_VERIFY_WAIT)?;
    }
    Ok(())
}

fn plan_files(places: &Places, release: &Release, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    if !release.installed {
        actions.extend([Action::Release, Action::Current]);
    }
    let link = places.link();
    match std::fs::read_link(&link) {
        Ok(to) if to == places.nier() => {}
        _ if link.symlink_metadata().is_err() => actions.push(Action::Link),
        _ => notes.push(format!("{} is not Nier's: left as is", places.short(&link))),
    }
}

fn plan_app(places: &Places, options: &Options, release: &Release, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    let (app, source) = (places.app(), release.dir.join("Nier.app"));
    if !options.desktop {
        if places.app_is_ours() {
            actions.push(Action::NoApp);
        }
    } else if !source.is_dir() {
        notes.push("this release has no desktop application".into());
    } else if !app.exists() {
        actions.push(Action::App);
    } else if !places.app_is_ours() {
        notes.push(format!("{} is not Nier's: left as is", places.short(&app)));
    } else if ["Contents/MacOS/nier-client", "Contents/Info.plist"].iter().any(|file| !update::same_bytes(&source.join(file), &app.join(file))) {
        actions.push(Action::App);
    }
}

fn plan_settings(places: &Places, options: &Options, release: &Release, actions: &mut Vec<Action>, notes: &mut Vec<String>) -> anyhow::Result<()> {
    let (vars, _) = settings::parse(&env::read_settings(&places.home)?);
    match vars.iter().find(|(name, _)| name == SETTING) {
        None => {
            let url = match &options.update_url {
                Some(url) => url.clone(),
                None => own_updates(&release.dir)?.unwrap_or_else(|| FEED_URL.into()),
            };
            actions.push(Action::Settings(url));
        }
        Some((_, value)) => {
            if options.update_url.as_ref().is_some_and(|url| url != value.trim_end_matches('/')) {
                notes.push(format!("{SETTING} already set in nier.env: kept the file's value"));
            }
            if !files::is_private(&env::file(&places.home))? {
                actions.push(Action::Private);
            }
        }
    }
    let folders = places.trusted_folders();
    if !folder_trust::missing(&places.claude_json(), &folders.iter().collect::<Vec<_>>())?.is_empty() {
        if claude_processes(&places.processes.processes(), std::process::id()).is_empty() {
            actions.push(Action::Trust);
        } else {
            notes.push("folders not trusted yet: quit Claude Code, then run nier setup install again".into());
        }
    }
    Ok(())
}

fn plan_agents(places: &Places, actions: &mut Vec<Action>) {
    let tmux = places.tmux();
    let agents = [tmux.as_ref().map(|_| Agent::Tmux), Some(Agent::Update), Some(Agent::Server)];
    for agent in agents.into_iter().flatten() {
        let text = plist(agent, &places.launchd.prefix, &places.nier(), &places.home, tmux.as_deref().unwrap_or(Path::new("tmux")));
        if std::fs::read_to_string(places.launchd.file(agent)).ok().as_ref() != Some(&text) {
            actions.push(Action::Agent(agent, text));
        }
    }
}

async fn plan_mcp(places: &Places, options: &Options, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    let Some(claude) = places.claude() else { return };
    let ours = places.nier().to_string_lossy().into_owned();
    match (mcp_command(&claude).await, options.mcp) {
        (Some(command), Some(false)) if command == ours => actions.push(Action::McpRemove(claude)),
        (Some(command), _) if command != ours => notes.push(format!("MCP server nier uses another command ({command}): left as is")),
        (None, choice) if choice != Some(false) => actions.push(Action::McpAdd(claude)),
        _ => {}
    }
}

/// Loads the agents, and brings the server up or restarts it on what changed; true when it did something.
fn start(places: &Places, changed: bool, say: &dyn Fn(&str)) -> anyhow::Result<bool> {
    let mut did = false;
    for agent in [Agent::Tmux, Agent::Update] {
        if places.launchd.file(agent).is_file() && places.launchd.load(agent)? {
            did = true;
        }
    }
    match places.launchd.state(Agent::Server)? {
        Some((_, Some(_))) if !changed => return Ok(did),
        Some((_, Some(_))) => {
            say("restart Nier");
            places.launchd.restart(Agent::Server)?;
        }
        _ => {
            say("start Nier");
            places.launchd.start(Agent::Server)?;
        }
    }
    Ok(true)
}

/// The build of the server that answers.
async fn answer(places: &Places) -> anyhow::Result<String> {
    let address = places.address();
    let deadline = tokio::time::Instant::now() + ANSWER_WAIT;
    loop {
        if let Some(body) = health(&address).await {
            return Ok(body["build"].as_str().unwrap_or_default().to_string());
        }
        if tokio::time::Instant::now() >= deadline {
            let log = places.home.join(".local/state/nier/logs/serve.log");
            anyhow::bail!("Nier did not answer http://{address}/api/health within {} s: see {}", ANSWER_WAIT.as_secs(), log.display());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub async fn install(places: &mut Places, options: &Options, say: &dyn Fn(&str)) -> anyhow::Result<()> {
    if update::in_progress(&places.lib()) {
        anyhow::bail!("an update is running: try again when it has ended");
    }
    let release = Release::find(places, options)?;
    let mut notes = Vec::new();
    if release.installed {
        notes.push(format!("installed: release {} (nier update apply changes versions)", release.build));
    }
    let mut actions = Vec::new();
    plan_files(places, &release, &mut actions, &mut notes);
    plan_app(places, options, &release, &mut actions, &mut notes);
    plan_settings(places, options, &release, &mut actions, &mut notes)?;
    plan_agents(places, &mut actions);
    plan_mcp(places, options, &mut actions, &mut notes).await;
    if options.dry_run {
        actions.iter().for_each(|a| say(&format!("would: {}", a.label(places, &release))));
        if places.launchd.state(Agent::Server)?.is_none() {
            say("would: start Nier");
        }
        notes.extend(places.missing());
        notes.iter().for_each(|n| say(&format!("note: {n}")));
        say("dry run, nothing changed");
        return Ok(());
    }
    for action in &actions {
        say(&action.label(places, &release));
        action.apply(places, &release).await.map_err(|e| anyhow::anyhow!("{}: {e}", action.label(places, &release)))?;
    }
    let changed = actions.iter().any(|a| matches!(a, Action::Current | Action::Settings(_)));
    let started = start(places, changed, say)?;
    let build = answer(places).await?;
    if actions.is_empty() && !started {
        say("nothing to change");
    } else {
        say(&format!("health: Nier answers, build {build}"));
    }
    if build != release.build {
        notes.push(format!("the running build ({build}) is not the installed one ({}): restart Nier", release.build));
    }
    notes.extend(places.missing());
    notes.iter().for_each(|n| say(&format!("note: {n}")));
    Ok(())
}
