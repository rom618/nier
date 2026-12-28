//! Whether a capture can be taken, the download of the browser image, and what Nier removes.
use super::container::{IMAGE, LABEL, instance, remove};
use crate::AppState;
use crate::config::Config;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

const ANSWER_WAIT: Duration = Duration::from_secs(10);
const NEEDED: u64 = 4 << 30;
const ROOTLESS_SINCE: (u32, u32) = (29, 5);

#[derive(Debug, PartialEq)]
pub enum Ready {
    Yes { program: String, image: String },
    No { why: String },
}

#[derive(Default)]
pub enum Download {
    #[default]
    Idle,
    Running {
        since: Instant,
    },
    Failed(String),
}

enum Trouble {
    Absent,
    Failed(String),
}

async fn run(program: &str, args: &[&str], limit: Option<Duration>) -> Result<String, Trouble> {
    let call = tokio::process::Command::new(program).args(args).stdin(Stdio::null()).kill_on_drop(true).output();
    let done = match limit {
        Some(limit) => tokio::time::timeout(limit, call).await.map_err(|_| Trouble::Failed(format!("no answer within {} s", limit.as_secs())))?,
        None => call.await,
    };
    match done {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        Ok(out) => {
            let errors = String::from_utf8_lossy(&out.stderr);
            Err(Trouble::Failed(errors.lines().map(str::trim).find(|l| !l.is_empty()).map_or_else(|| out.status.to_string(), str::to_string)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Trouble::Absent),
        Err(e) => Err(Trouble::Failed(e.to_string())),
    }
}

fn older(version: &str, than: (u32, u32)) -> bool {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) < than
}

/// The folder Docker keeps its images in, or why it cannot be used.
async fn daemon(program: &str) -> Result<PathBuf, String> {
    let said = match run(program, &["info", "--format", "{{.ServerVersion}}|{{.DockerRootDir}}|{{.SecurityOptions}}"], Some(ANSWER_WAIT)).await {
        Ok(said) => said,
        Err(Trouble::Absent) => return Err("Needs Docker, which is not installed.".into()),
        Err(Trouble::Failed(why)) => return Err(format!("Docker is installed but does not answer: {why}")),
    };
    let mut fields = said.splitn(3, '|');
    let (version, root, security) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""), fields.next().unwrap_or(""));
    if security.contains("rootless") && older(version, ROOTLESS_SINCE) {
        return Err(format!("Docker without administrator rights reaches the pages of this computer from version 29.5; this one is {version}."));
    }
    Ok(PathBuf::from(root))
}

async fn there(program: &str, image: &str) -> bool {
    run(program, &["image", "inspect", "--format", "{{.Id}}", image], Some(ANSWER_WAIT)).await.is_ok()
}

fn set(state: &AppState, download: Download) {
    if let Ok(mut held) = state.capture.download.lock() {
        *held = download;
    }
}

/// The one answer on whether a capture can be taken now.
pub async fn ready(state: &AppState) -> Ready {
    let no = |why: String| Ready::No { why };
    if !state.config.capture {
        return no("Captures are off.".into());
    }
    if !state.config.capture_here {
        return no("Captures work on Linux with Docker only.".into());
    }
    let program = &state.config.docker_bin;
    if let Err(why) = daemon(program).await {
        return no(why);
    }
    if there(program, IMAGE).await {
        return Ready::Yes { program: program.clone(), image: IMAGE.into() };
    }
    no(match state.capture.download.lock().as_deref() {
        Ok(Download::Running { since }) => format!("The browser image is still downloading (about 1 GB, started {} min ago). Go on with your work and call again later.", since.elapsed().as_secs() / 60),
        Ok(Download::Failed(why)) => why.clone(),
        _ => "The browser image is not on this computer. Restart Nier to download it.".into(),
    })
}

/// The images Nier downloaded itself, one per line: the only ones it may remove.
fn record(config: &Config) -> PathBuf {
    config.db_path.with_file_name("capture-images")
}

fn downloaded(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
}

fn write_downloaded(path: &Path, images: &[String]) {
    let written = if images.is_empty() { std::fs::remove_file(path) } else { std::fs::write(path, images.join("\n")) };
    if let Err(e) = written
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, "the list of downloaded capture images was not saved");
    }
}

/// Removes what Nier downloaded, except `keep`. An image still in use stays listed for the next start.
async fn discard(program: &str, config: &Config, keep: Option<&str>) {
    let path = record(config);
    let mut left = Vec::new();
    for image in downloaded(&path) {
        if Some(image.as_str()) == keep || (run(program, &["image", "rm", &image], Some(ANSWER_WAIT)).await.is_err() && there(program, &image).await) {
            left.push(image);
        }
    }
    write_downloaded(&path, &left);
}

/// The containers a run of this Nier that died may have left.
async fn sweep(program: &str, config: &Config) {
    let filter = format!("label={LABEL}={}", instance(&config.db_path));
    if let Ok(ids) = run(program, &["ps", "-aq", "--filter", &filter], Some(ANSWER_WAIT)).await {
        for id in ids.split_whitespace() {
            remove(program, id).await;
        }
    }
}

async fn fetch(state: &AppState) {
    let program = state.config.docker_bin.clone();
    let Ok(root) = daemon(&program).await else { return };
    if !there(&program, IMAGE).await {
        let free = root.ancestors().find_map(|folder| state.disk.free_of(folder).ok());
        if let Some(free) = free.filter(|free| *free < NEEDED) {
            return set(state, Download::Failed(format!("The browser image needs 4 GB free on disk and only {:.1} GB are. Free some, then restart Nier.", free as f64 / f64::from(1 << 30))));
        }
        set(state, Download::Running { since: Instant::now() });
        match run(&program, &["pull", "--quiet", IMAGE], None).await {
            Ok(_) => {
                let path = record(&state.config);
                let mut images = downloaded(&path);
                images.push(IMAGE.to_string());
                images.dedup();
                write_downloaded(&path, &images);
            }
            Err(trouble) => {
                let why = match trouble {
                    Trouble::Absent => "Docker is not installed".to_string(),
                    Trouble::Failed(why) => why,
                };
                return set(state, Download::Failed(format!("The browser image could not be downloaded: {why}. Restart Nier to try again.")));
            }
        }
        set(state, Download::Idle);
    }
    // A release that changes the image removes the old one only once the new one is here.
    discard(&program, &state.config, Some(IMAGE)).await;
}

/// At start: nothing at all off Linux or while captures were never on; else what the switch asks.
pub async fn at_start(state: &AppState) {
    if !state.config.capture_here {
        return;
    }
    let program = state.config.docker_bin.clone();
    if state.config.capture {
        sweep(&program, &state.config).await;
        fetch(state).await;
    } else if record(&state.config).exists() {
        sweep(&program, &state.config).await;
        discard(&program, &state.config, None).await;
    }
}
