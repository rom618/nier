use nier::services::capture::container::{IMAGE, LABEL, Launch, profile};
use std::process::Command;
use std::time::Duration;

/// A real Docker with the image already there, else the test says that it did not run.
pub fn launch(test: &str) -> Option<Launch> {
    let there = Command::new("docker").args(["image", "inspect", IMAGE]).output().is_ok_and(|o| o.status.success());
    if !there {
        println!("skipped: no container program");
        return None;
    }
    Some(Launch { program: "docker".into(), image: IMAGE.into(), instance: format!("test-{}-{test}", std::process::id()), profile: profile() })
}

/// The containers of this label only.
pub fn left(instance: &str) -> String {
    let out = Command::new("docker").args(["ps", "-a", "--filter", &format!("label={LABEL}={instance}"), "--format", "{{.Names}}"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub async fn none_left(instance: &str) {
    let until = tokio::time::Instant::now() + Duration::from_secs(5);
    while !left(instance).is_empty() {
        assert!(tokio::time::Instant::now() < until, "still there: {}", left(instance));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
