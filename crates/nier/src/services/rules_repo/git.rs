//! A repository at a git address: fetched into a store Nier owns, then only its listed files are written out of the commit.
//! Nothing is checked out, so no hook, filter, link or submodule of the repository runs or is followed.

use crate::util::said::shown;
use super::{MANIFEST, NOT_A_REPOSITORY, Read, read_folder};
use crate::platform::group::{self, Group};
use crate::util::time::now_ms;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
/// `ext::` and other helpers run a command named by the address.
const PROTOCOLS: &str = "file:http:https:ssh";
const FILE_MAX_BYTES: usize = 256 * 1024;
const FILES_MAX: usize = 400;
/// What one read may download: a server without partial clone sends the whole repository.
const DOWNLOAD_MAX_BYTES: u64 = 50 * 1024 * 1024;
const WEIGH_EVERY: Duration = Duration::from_millis(100);
/// git may outlive a restart of Nier: it must give up on a silent server by itself, after `TIMEOUT` too.
const HTTP_LIMITS: [&str; 4] = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=60"];
const SSH_LIMITS: &str = "-o ConnectTimeout=60 -o ServerAliveInterval=15 -o ServerAliveCountMax=4";

struct Entry {
    mode: String,
    oid: String,
    path: String,
}

enum Failure {
    /// Said to the person as it is.
    Refused(String),
    /// Git's own words, for the log.
    Git(String),
    Silent,
    Slow,
    TooBig,
}

impl Failure {
    fn plain(self) -> String {
        match self {
            Failure::Refused(why) => why,
            Failure::Git(said) => {
                tracing::warn!(said = %said.trim(), "git could not read the rules repository");
                sentence(&said).into()
            }
            Failure::Silent => shown!("No answer from this address within a minute").into(),
            Failure::Slow => shown!("The download took too long: over a minute").into(),
            Failure::TooBig => format!("The repository is over {} MB, the most Nier downloads", DOWNLOAD_MAX_BYTES / (1024 * 1024)),
        }
    }
}

fn sentence(said: &str) -> &'static str {
    let said = said.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if any(&["authentication failed", "could not read username", "could not read password", "permission denied", "access denied", "error: 401", "error: 403", "terminal prompts disabled"]) {
        shown!("No access to this address: it asks for a sign-in this computer does not have")
    } else if any(&["could not resolve", "failed to connect", "couldn't connect", "connection refused", "connection reset", "timed out", "unable to connect", "operation too slow"]) {
        shown!("No answer from this address")
    } else if any(&["does not appear to be a git repository", "not found", "does not exist", "error: 404", "no such file"]) {
        "Nothing found at this address"
    } else {
        "Git could not read this address"
    }
}

fn weight(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| if e.file_type().is_ok_and(|t| t.is_dir()) { weight(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()
}

struct Store {
    dir: PathBuf,
    ssh: String,
}

impl Store {
    async fn git(&self, args: &[&str]) -> Result<Vec<u8>, Failure> {
        let mut cmd = tokio::process::Command::new("git");
        cmd.arg("--git-dir").arg(&self.dir).args(["-c", "core.hooksPath=no-hooks"]).args(HTTP_LIMITS).args(args).kill_on_drop(true);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_ALLOW_PROTOCOL", PROTOCOLS).env("GIT_SSH_COMMAND", &self.ssh);
        // Empty rather than unset: git then does not fall back to the password program of the person's settings.
        cmd.env("GIT_ASKPASS", "").env("SSH_ASKPASS", "");
        group::lead(&mut cmd);
        let failed = |e: std::io::Error| Failure::Refused(format!("git: {e}"));
        let child = cmd.spawn().map_err(failed)?;
        let helpers = Group::of(&child).map_err(failed)?;
        let run = child.wait_with_output();
        let silent = tokio::time::sleep(TIMEOUT);
        tokio::pin!(run, silent);
        let mut weigh = tokio::time::interval(WEIGH_EVERY);
        let objects = self.dir.join("objects");
        let held = weight(&objects);
        let out = loop {
            tokio::select! {
                out = &mut run => break out.map_err(failed)?,
                () = &mut silent => return Err(if weight(&objects) > held { Failure::Slow } else { Failure::Silent }),
                _ = weigh.tick() => if weight(&objects) > DOWNLOAD_MAX_BYTES { return Err(Failure::TooBig) },
            }
        };
        helpers.ended();
        if weight(&objects) > DOWNLOAD_MAX_BYTES {
            return Err(Failure::TooBig);
        }
        if !out.status.success() {
            return Err(Failure::Git(String::from_utf8_lossy(&out.stderr).into_owned()));
        }
        Ok(out.stdout)
    }

    /// A new store for each read: it weighs what this read downloads and holds no lock a stopped git left.
    async fn create(dir: PathBuf, address: &str) -> Result<Self, Failure> {
        if address.starts_with('-') {
            return Err(Failure::Refused("Not a git address".into()));
        }
        if address.starts_with("git://") {
            return Err(Failure::Refused("git:// is not accepted, as anyone on the way can change what it carries: use https or ssh".into()));
        }
        remove(&dir)?;
        std::fs::create_dir_all(&dir).map_err(|e| Failure::Refused(e.to_string()))?;
        let mut store = Self { dir, ssh: "ssh".into() };
        store.git(&["init", "--quiet", "--bare", "--template="]).await?;
        let own = match std::env::var("GIT_SSH_COMMAND") {
            Ok(own) => Some(own),
            Err(_) => store.git(&["config", "--get", "core.sshCommand"]).await.ok().map(|out| String::from_utf8_lossy(&out).trim().to_string()),
        };
        // ssh keeps the first value of an option, so what the person's command sets wins.
        store.ssh = format!("{} -o BatchMode=yes {SSH_LIMITS}", own.as_deref().unwrap_or("ssh"));
        store.git(&["config", "remote.origin.url", address]).await?;
        Ok(store)
    }

    /// The last commit, without the files when the server can leave them out.
    async fn fetch(&self) -> Result<(), Failure> {
        let fetch = ["fetch", "--quiet", "--depth=1", "--no-tags", "--no-recurse-submodules"];
        let filtered = [&fetch[..], &["--filter=blob:none", "origin", "HEAD"]].concat();
        match self.git(&filtered).await {
            Err(Failure::Git(said)) if said.contains("filter") => self.git(&[&fetch[..], &["origin", "HEAD"]].concat()).await,
            other => other,
        }
        .map(|_| ())
    }

    /// Downloads those of `entries` the fetch left out.
    async fn download(&self, entries: &[&Entry]) -> Result<(), Failure> {
        let listed = self.git(&["rev-list", "--objects", "--missing=print", "FETCH_HEAD"]).await?;
        let listed = String::from_utf8_lossy(&listed);
        let missing: HashSet<&str> = listed.lines().filter_map(|l| l.strip_prefix('?')).collect();
        let wanted: Vec<&str> = entries.iter().map(|e| e.oid.as_str()).filter(|oid| missing.contains(oid)).collect();
        if wanted.is_empty() {
            return Ok(());
        }
        let fetch = ["-c", "fetch.negotiationAlgorithm=noop", "fetch", "--quiet", "--no-tags", "--no-recurse-submodules", "--no-write-fetch-head", "--filter=blob:none", "origin"];
        self.git(&[&fetch[..], &wanted[..]].concat()).await.map(|_| ())
    }

    async fn tree(&self) -> Result<Vec<Entry>, Failure> {
        let out = self.git(&["ls-tree", "-r", "-z", "--full-tree", "FETCH_HEAD"]).await?;
        let entry = |line: &[u8]| {
            let (head, path) = std::str::from_utf8(line).ok()?.split_once('\t')?;
            let mut head = head.split_whitespace();
            let (mode, _, oid) = (head.next()?, head.next()?, head.next()?);
            Some(Entry { mode: mode.into(), oid: oid.into(), path: path.into() })
        };
        Ok(out.split(|b| *b == 0).filter_map(entry).collect())
    }

    async fn write(&self, into: &Path, entry: &Entry) -> Result<(), Failure> {
        let path = Path::new(&entry.path);
        if path.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(Failure::Refused(format!("{}: outside the repository", entry.path)));
        }
        match entry.mode.as_str() {
            "120000" => return Err(Failure::Refused(format!("{}: a link, and links are not followed", entry.path))),
            "160000" => return Err(Failure::Refused(format!("{}: a submodule, which Nier does not read", entry.path))),
            _ => {}
        }
        let text = self.git(&["cat-file", "blob", &entry.oid]).await?;
        if text.len() > FILE_MAX_BYTES {
            return Err(Failure::Refused(format!("{} is over {} KB", entry.path, FILE_MAX_BYTES / 1024)));
        }
        let full = into.join(path);
        std::fs::create_dir_all(full.parent().unwrap_or(into)).map_err(|e| Failure::Refused(e.to_string()))?;
        std::fs::write(full, text).map_err(|e| Failure::Refused(format!("{}: {e}", entry.path)))
    }

    async fn export(&self, into: &Path) -> Result<(), Failure> {
        let entries = self.tree().await?;
        let manifest = entries.iter().find(|e| e.path == MANIFEST).ok_or_else(|| Failure::Refused(NOT_A_REPOSITORY.into()))?;
        std::fs::create_dir_all(into).map_err(|e| Failure::Refused(e.to_string()))?;
        self.download(&[manifest]).await?;
        self.write(into, manifest).await?;
        let (files, folders) = listed(&std::fs::read_to_string(into.join(MANIFEST)).map_err(|e| Failure::Refused(e.to_string()))?);
        let listed: Vec<&Entry> = entries.iter().filter(|e| wanted(e, &files, &folders)).collect();
        if listed.len() > FILES_MAX {
            return Err(Failure::Refused(format!("{MANIFEST} lists more than {FILES_MAX} files")));
        }
        let files: Vec<&Entry> = listed.iter().copied().filter(|e| !matches!(e.mode.as_str(), "120000" | "160000")).collect();
        self.download(&files).await?;
        for entry in listed {
            self.write(into, entry).await?;
        }
        Ok(())
    }
}

/// The files and folders `nier.json` lists; an unreadable one lists nothing, and reading it says why.
fn listed(manifest: &str) -> (Vec<String>, Vec<String>) {
    let value: serde_json::Value = serde_json::from_str(manifest.trim_start_matches('\u{feff}')).unwrap_or_default();
    let of = |key: &str| value["rules"].as_array().into_iter().flatten().filter_map(|rule| rule[key].as_str()).map(|p| p.trim_end_matches('/').to_string()).collect();
    (of("file"), of("folder"))
}

fn wanted(entry: &Entry, files: &[String], folders: &[String]) -> bool {
    let below = |folder: &String| entry.path.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/')) && entry.path.ends_with(".md");
    files.contains(&entry.path) || folders.iter().any(|folder| entry.path == *folder || below(folder))
}

fn remove(folder: &Path) -> Result<(), Failure> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Failure::Refused(format!("{}: {e}", folder.display()))),
        _ => Ok(()),
    }
}

/// Returns the commit it wrote out.
async fn write_out(address: &str, store: &Path, into: &Path) -> Result<String, Failure> {
    remove(into)?;
    let store = Store::create(store.to_path_buf(), address).await?;
    store.fetch().await?;
    let commit = store.git(&["rev-parse", "FETCH_HEAD"]).await?;
    store.export(into).await?;
    Ok(String::from_utf8_lossy(&commit).trim().to_string())
}

/// The folders of `text/`, oldest first: `<when first read>-<commit>`.
fn versions(text: &Path) -> Vec<(i64, PathBuf)> {
    let entries = std::fs::read_dir(text).into_iter().flatten().flatten();
    let mut found: Vec<(i64, PathBuf)> = entries.filter_map(|e| Some((e.file_name().to_str()?.split_once('-')?.0.parse().ok()?, e.path()))).collect();
    found.sort();
    found
}

/// Removes the versions replaced before the oldest session that may still go on began; the last one always stays.
pub fn prune(home: &Path, oldest_open: Option<i64>) {
    for pair in versions(&home.join("text")).windows(2) {
        if oldest_open.is_none_or(|started| started >= pair[1].0)
            && let Err(e) = std::fs::remove_dir_all(&pair[0].1)
        {
            tracing::warn!(error = %e, "an old version of the rules repository is left on disk");
        }
    }
}

/// Removes what a read cut short left behind.
pub fn clean(home: &Path) {
    for name in ["git", "next"] {
        if let Err(why) = remove(&home.join(name)) {
            tracing::warn!(why = %why.plain(), "what a read of the rules repository left is still there");
        }
    }
}

/// Fetches the address into `home` and reads it. A new commit gets its own folder: conversations were given paths into the one before.
/// The same commit is written again under the same name, so what was changed or lost on disk is never read as the repository's.
pub async fn read_address(address: &str, home: &Path) -> Result<Read, Vec<String>> {
    let one = |f: Failure| vec![f.plain()];
    let (store, next, text): (PathBuf, PathBuf, PathBuf) = (home.join("git"), home.join("next"), home.join("text"));
    let written = write_out(address, &store, &next).await;
    let cleared = remove(&store);
    let commit = written.map_err(one)?;
    cleared.map_err(one)?;
    read_folder(&next)?;
    let last = versions(&text).pop().map(|(_, path)| path).filter(|path| path.to_string_lossy().ends_with(&commit));
    let folder = last.unwrap_or_else(|| text.join(format!("{}-{commit}", now_ms())));
    std::fs::create_dir_all(&text).map_err(|e| vec![e.to_string()])?;
    remove(&folder).map_err(one)?;
    std::fs::rename(&next, &folder).map_err(|e| vec![e.to_string()])?;
    read_folder(&folder)
}
