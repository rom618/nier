use super::Env;
use nier::db::workers as workers_q;
use serde_json::{Value, json};
use std::path::Path;

/// A rules repository made for one test.
pub struct Repo {
    dir: tempfile::TempDir,
}

impl Repo {
    pub fn raw(manifest: &str) -> Self {
        Self { dir: tempfile::tempdir().unwrap() }.file("nier.json", manifest)
    }

    pub fn new(rules: Value) -> Self {
        Self::raw(&json!({"format": 1, "name": "garden-rules", "title": "Garden rules", "rules": rules}).to_string())
    }

    pub fn file(self, path: &str, content: &str) -> Self {
        let full = self.dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, content).unwrap();
        self
    }

    pub fn executable(self, path: &str) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(self.dir.path().join(path), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = path;
        self
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

pub async fn rules(env: &Env) -> Vec<Value> {
    let (status, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(status, 200, "{view}");
    view["rules"].as_array().unwrap().clone()
}

pub fn rule<'a>(rules: &'a [Value], id: &str) -> &'a Value {
    rules.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no rule {id}: {rules:?}"))
}

pub async fn switch(env: &Env, id: &str, on: bool) -> u16 {
    env.call("PUT", &format!("/api/rules/{id}"), Some(json!({"on": on}))).await.0.as_u16()
}

/// What the worker of this thread was started with, after its first message.
pub async fn start_message(env: &Env, thread: i64) -> String {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    env.engine.spec(&worker.tmux_name).unwrap().bootstrap.unwrap()
}

/// The start message of a new conversation.
pub async fn started(env: &Env, topic: &str) -> String {
    let thread = env.new_thread(topic).await;
    start_message(env, thread).await
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The repository as a git address serves it: a bare copy, pushed to.
pub struct Served {
    dir: tempfile::TempDir,
    pub work: Repo,
}

impl Served {
    pub fn address(&self) -> String {
        format!("file://{}", self.bare().display())
    }

    pub fn bare(&self) -> std::path::PathBuf {
        self.dir.path().join("rules.git")
    }

    pub fn push(&self) {
        git(self.work.path(), &["add", "-A"]);
        git(self.work.path(), &["commit", "-qm", "change"]);
        git(self.work.path(), &["push", "-q", self.bare().to_str().unwrap(), "HEAD:refs/heads/main"]);
    }
}

impl Repo {
    pub fn served(self) -> Served {
        let dir = tempfile::tempdir().unwrap();
        git(self.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["init", "-q", "--bare", "-b", "main", "rules.git"]);
        let served = Served { dir, work: self };
        served.push();
        served
    }
}
