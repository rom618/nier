use super::supervisor::env;
use crate::cli::service_words::health_at;
pub use crate::cli::service_words::{Verb, parse};
use crate::platform::{dirs, files, ipc, service};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Longer than the supervisor waits for the server to end.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
const LAUNCH_WAIT: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub verb: Verb,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Where the supervisor listens: one per user profile.
pub fn address(home: &Path) -> PathBuf {
    [".local", "state", "nier", "run", "service.sock"].iter().fold(home.to_path_buf(), |dir, part| dir.join(part))
}

async fn exchange(mut stream: ipc::Stream, verb: Verb) -> anyhow::Result<Reply> {
    let mut line = serde_json::to_vec(&Request { verb })?;
    line.push(b'\n');
    stream.write_all(&line).await?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).await?;
    Ok(serde_json::from_str(&answer)?)
}

/// `None` when no supervisor is running.
pub async fn send(home: &Path, verb: Verb) -> anyhow::Result<Option<Reply>> {
    let stream = match ipc::connect(&address(home)).await {
        Ok(stream) => stream,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::anyhow!("cannot reach the supervisor: {e}")),
    };
    let reply = tokio::time::timeout(ANSWER_WAIT, exchange(stream, verb)).await.map_err(|_| anyhow::anyhow!("the supervisor did not answer"))??;
    Ok(Some(reply))
}

fn program(home: &Path) -> anyhow::Result<PathBuf> {
    let name = files::exe_name("nierw");
    let installed = home.join(".local").join("lib").join("nier").join(&name);
    if installed.is_file() {
        return Ok(installed);
    }
    Ok(std::env::current_exe()?.with_file_name(name))
}

async fn launch(home: &Path, verb: Verb) -> anyhow::Result<Reply> {
    let program = program(home)?;
    service::spawn_detached(&program).map_err(|e| anyhow::anyhow!("cannot start {}: {e}", program.display()))?;
    let deadline = tokio::time::Instant::now() + LAUNCH_WAIT;
    loop {
        if let Some(reply) = send(home, verb).await? {
            return Ok(reply);
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!("{} did not come up", program.display());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn health(home: &Path) -> anyhow::Result<()> {
    let env = env::build(home)?;
    health_at(&env.text("NIER_HTTP").unwrap_or_default()).await
}

async fn status(home: &Path) -> anyhow::Result<()> {
    let Some(reply) = send(home, Verb::Status).await? else {
        anyhow::bail!("nier is stopped: the supervisor is not running");
    };
    match reply.pid {
        Some(pid) => println!("nier: {} (pid {pid})", reply.state),
        None => anyhow::bail!("nier is {}{}", reply.state, reply.error.map(|e| format!(": {e}")).unwrap_or_default()),
    }
    health(home).await?;
    println!("health: ok");
    Ok(())
}

pub async fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let verb = parse(&args).map_err(anyhow::Error::msg)?;
    let home = dirs::home_opt().ok_or_else(|| anyhow::anyhow!("USERPROFILE is not set"))?;
    if verb == Verb::Status {
        return status(&home).await;
    }
    let reply = match send(&home, verb).await? {
        Some(reply) => reply,
        None if matches!(verb, Verb::Start | Verb::Restart | Verb::Update) => {
            // A new supervisor starts the server itself: restarting it again would only cut it short.
            launch(&home, if verb == Verb::Restart { Verb::Start } else { verb }).await?
        }
        None => return Ok(()),
    };
    if !reply.ok {
        anyhow::bail!(reply.error.unwrap_or_else(|| "the supervisor refused".into()));
    }
    Ok(())
}
