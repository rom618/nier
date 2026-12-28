#![cfg(unix)]
mod common;
use common::capture::{launch, left, none_left};
use nier::services::capture::container::{Container, IMAGE, Launch, profile};
use nier::services::capture::{Fault, settle};
use serde_json::{Value, json};
use std::time::Duration;

async fn page(container: &mut Container) -> Result<String, Fault> {
    let target = container.pipe.call(None, "Target.createTarget", json!({"url": "about:blank"})).await?;
    let attached = container.pipe.call(None, "Target.attachToTarget", json!({"targetId": target["targetId"], "flatten": true})).await?;
    Ok(attached["sessionId"].as_str().unwrap_or("").to_string())
}

async fn evaluate(container: &mut Container, expression: &str) -> Result<Value, Fault> {
    let session = page(container).await?;
    Ok(container.pipe.call(Some(&session), "Runtime.evaluate", json!({"expression": expression, "awaitPromise": true})).await?)
}

#[tokio::test]
async fn the_browser_answers_and_nothing_is_left_after_it() {
    let Some(launch) = launch("answers") else { return };
    let mut container = Container::start(&launch).unwrap();
    let limit = Duration::from_secs(45);
    let done = tokio::time::timeout(limit, async { Ok::<_, Fault>(container.pipe.call(None, "Browser.getVersion", json!({})).await?) }).await;
    let version = settle(container, done, limit, "at start").await.unwrap();
    assert!(version["product"].as_str().unwrap().contains("Chrome/"), "{version}");
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn nier_side_killed_leaves_no_container() {
    let Some(launch) = launch("killed") else { return };
    let mut container = Container::start(&launch).unwrap();
    container.pipe.call(None, "Browser.getVersion", json!({})).await.unwrap();
    assert!(!left(&launch.instance).is_empty());
    drop(container);
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn a_deadline_says_where_it_stopped_and_leaves_no_container() {
    let Some(launch) = launch("late") else { return };
    let mut container = Container::start(&launch).unwrap();
    container.pipe.call(None, "Browser.getVersion", json!({})).await.unwrap();
    let limit = Duration::from_secs(3);
    let done = tokio::time::timeout(limit, evaluate(&mut container, "new Promise(() => {})")).await;
    let err = settle(container, done, limit, "during step 3").await.unwrap_err();
    assert_eq!(err.to_string(), "Stopped after 3 s, during step 3.");
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn the_memory_ceiling_is_named_and_leaves_no_container() {
    let Some(launch) = launch("memory") else { return };
    let mut container = Container::start(&launch).unwrap();
    let limit = Duration::from_secs(45);
    let done = tokio::time::timeout(limit, evaluate(&mut container, "const kept = []; for (;;) kept.push(new Uint8Array(64 << 20).fill(1))")).await;
    let err = settle(container, done, limit, "while loading").await.unwrap_err();
    assert_eq!(err.to_string(), "The browser ran out of its 1 GB of memory.");
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn a_docker_that_does_not_answer_is_quoted() {
    let dir = tempfile::tempdir().unwrap();
    let program = common::fake_program(dir.path(), "docker", "echo 'Cannot connect to the Docker daemon. Is it running?' >&2\nexit 125");
    let launch = Launch { program: program.display().to_string(), image: IMAGE.into(), instance: "test-none".into(), profile: profile() };
    let mut container = Container::start(&launch).unwrap();
    let limit = Duration::from_secs(10);
    let done = tokio::time::timeout(limit, async { Ok::<_, Fault>(container.pipe.call(None, "Browser.getVersion", json!({})).await?) }).await;
    let err = settle(container, done, limit, "at start").await.unwrap_err();
    assert_eq!(err.to_string(), "Docker is installed but does not answer: Cannot connect to the Docker daemon. Is it running?");
}

#[tokio::test]
async fn the_browser_has_no_way_out_but_a_proxy_that_refuses() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let program = common::fake_program(dir.path(), "docker", &format!("echo \"$*\" > {0}.part && mv {0}.part {0}\nexec sleep 30", args.display()));
    let launch = Launch { program: program.display().to_string(), image: IMAGE.into(), instance: "test-none".into(), profile: profile() };
    let _container = Container::start(&launch).unwrap();
    common::wait_for("the browser's command", async || args.exists()).await;
    let asked = std::fs::read_to_string(&args).unwrap();
    for flag in ["--proxy-bypass-list='<-loopback>;localhost;*.localhost;127.0.0.1;[::1]'", "--force-webrtc-ip-handling-policy=disable_non_proxied_udp", "--host-resolver-rules='MAP * ~NOTFOUND,"] {
        assert!(asked.contains(flag), "{flag}: {asked}");
    }
    let port: u16 = asked.split("--proxy-server=http://127.0.0.1:").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let mut proxy = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    proxy.write_all(b"CONNECT outside.example:443 HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = String::new();
    proxy.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
}
