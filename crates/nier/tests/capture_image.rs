#![cfg(target_os = "linux")]
mod common;
use nier::services::capture::container::IMAGE;
use nier::services::capture::image::{Ready, at_start, ready};
use std::sync::Arc;

/// A `docker` that logs what it is asked: the image is "there" while the file `there` exists.
async fn rig(info: &str, pull: &str) -> common::Env {
    let env = common::env().await;
    let dir = env.dir.path().display();
    let script = format!(
        "echo \"$@\" >> {dir}/asked\ncase \"$1 $2\" in\n'info --format') {info} ;;\n'image inspect') test -f {dir}/there ;;\n'image rm') rm {dir}/there ;;\n'ps -aq') test -f {dir}/left && cat {dir}/left ;;\n'rm -f') rm {dir}/left ;;\n'pull --quiet') {pull} ;;\nesac"
    );
    let program = common::fake_program(env.dir.path(), "docker", &script);
    switch(env, true, &program.display().to_string())
}

fn switch(mut env: common::Env, on: bool, program: &str) -> common::Env {
    let mut config = (*env.state.config).clone();
    config.capture = on;
    config.docker_bin = program.to_string();
    env.state.config = Arc::new(config);
    env
}

const INFO: &str = "echo '29.9.3|/var/lib/docker|[name=seccomp]'";

fn asked(env: &common::Env) -> String {
    std::fs::read_to_string(env.dir.path().join("asked")).unwrap_or_default()
}

async fn why(env: &common::Env) -> String {
    match ready(&env.state).await {
        Ready::No { why } => why,
        Ready::Yes { .. } => panic!("ready"),
    }
}

fn pulls(env: &common::Env) -> String {
    format!("touch {}/there", env.dir.path().display())
}

async fn working() -> common::Env {
    let env = rig(INFO, "true").await;
    let script = env.dir.path().join("docker");
    let text = std::fs::read_to_string(&script).unwrap().replace("'pull --quiet') true", &format!("'pull --quiet') {}", pulls(&env)));
    std::fs::write(&script, text).unwrap();
    env
}

#[tokio::test]
async fn on_another_system_than_linux_it_answers_one_line_and_downloads_nothing() {
    let mut env = rig(INFO, "true").await;
    let mut config = (*env.state.config).clone();
    config.capture_here = false;
    env.state.config = Arc::new(config);
    at_start(&env.state).await;
    assert_eq!(why(&env).await, "Captures work on Linux with Docker only.");
    assert_eq!(asked(&env), "");
}

#[tokio::test]
async fn off_runs_nothing_at_all() {
    let env = rig(INFO, "true").await;
    let program = env.state.config.docker_bin.clone();
    let env = switch(env, false, &program);
    at_start(&env.state).await;
    assert_eq!(why(&env).await, "Captures are off.");
    assert_eq!(asked(&env), "");
}

#[tokio::test]
async fn a_docker_that_cannot_be_used_gives_its_reason() {
    let env = rig(INFO, "true").await;
    let env = switch(env, true, "/nonexistent/docker");
    assert_eq!(why(&env).await, "Needs Docker, which is not installed.");
    let env = rig("echo 'permission denied on the socket' >&2; exit 1", "true").await;
    assert_eq!(why(&env).await, "Docker is installed but does not answer: permission denied on the socket");
    let env = rig("exec sleep 30", "true").await;
    assert_eq!(why(&env).await, "Docker is installed but does not answer: no answer within 10 s");
    let env = rig("echo '29.4.1|/home/a/docker|[name=rootless]'", "true").await;
    assert!(why(&env).await.starts_with("Docker without administrator rights"));
}

#[tokio::test]
async fn no_room_means_no_download() {
    let env = rig(INFO, "true").await;
    env.disk.set_free(1 << 30);
    at_start(&env.state).await;
    assert_eq!(why(&env).await, "The browser image needs 4 GB free on disk and only 1.0 GB are. Free some, then restart Nier.");
    assert!(!asked(&env).contains("pull"));
}

#[tokio::test]
async fn a_refusal_of_the_registry_is_quoted_and_nothing_is_removed() {
    let env = rig(INFO, "echo 'denied: not allowed' >&2; exit 1").await;
    at_start(&env.state).await;
    assert_eq!(why(&env).await, "The browser image could not be downloaded: denied: not allowed. Restart Nier to try again.");
    assert!(!asked(&env).contains("image rm") && !asked(&env).contains("rm -f"), "{}", asked(&env));
}

#[tokio::test]
async fn a_call_during_the_download_is_told_to_come_back() {
    let env = rig(INFO, "exec sleep 30").await;
    let state = env.state.clone();
    let download = tokio::spawn(async move { at_start(&state).await });
    common::wait_for("the download starting", async || asked(&env).contains("pull --quiet")).await;
    assert_eq!(why(&env).await, "The browser image is still downloading (about 1 GB, started 0 min ago). Go on with your work and call again later.");
    download.abort();
}

#[tokio::test]
async fn what_nier_downloaded_goes_with_the_switch_and_captures_stay() {
    let env = working().await;
    at_start(&env.state).await;
    assert!(matches!(ready(&env.state).await, Ready::Yes { image, .. } if image == IMAGE));
    let picture = env.dir.path().join("out-picture.png");
    std::fs::write(&picture, "x").unwrap();
    let program = env.state.config.docker_bin.clone();
    let env = switch(env, false, &program);
    at_start(&env.state).await;
    assert!(!env.dir.path().join("there").exists() && picture.exists(), "{}", asked(&env));
    let env = switch(env, true, &program);
    at_start(&env.state).await;
    assert!(env.dir.path().join("there").exists() && picture.exists());
}

#[tokio::test]
async fn an_image_that_was_there_before_nier_is_kept() {
    let env = working().await;
    std::fs::write(env.dir.path().join("there"), "").unwrap();
    at_start(&env.state).await;
    let program = env.state.config.docker_bin.clone();
    let env = switch(env, false, &program);
    at_start(&env.state).await;
    assert!(env.dir.path().join("there").exists());
    assert!(!asked(&env).contains("pull") && !asked(&env).contains("image rm"), "{}", asked(&env));
}

#[tokio::test]
async fn start_removes_the_containers_under_its_own_label_only() {
    let env = rig(INFO, "true").await;
    std::fs::write(env.dir.path().join("there"), "").unwrap();
    std::fs::write(env.dir.path().join("left"), "c0ffee\n").unwrap();
    at_start(&env.state).await;
    let label = format!("ps -aq --filter label=nier.capture={}", nier::services::capture::container::instance(&env.state.config.db_path));
    assert!(asked(&env).contains(&label) && asked(&env).contains("rm -f c0ffee"), "{}", asked(&env));
}
