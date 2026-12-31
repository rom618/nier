//! Alone in its binary: it changes the environment git is started with.
#![cfg(unix)]

mod common;

use serde_json::json;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;

#[test]
fn git_never_asks_for_a_password() {
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: String| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let (asked, ssh_args) = (dir.path().join("asked"), dir.path().join("ssh-args"));
    let ask = script("ask", format!("touch '{}'\necho x", asked.display()));
    let ssh = script("ssh", format!("echo \"$@\" >> '{}'\nexit 1", ssh_args.display()));
    // SAFETY: this is the only test of the binary and no other thread runs yet.
    unsafe {
        std::env::set_var("GIT_ASKPASS", &ask);
        std::env::set_var("SSH_ASKPASS", &ask);
        std::env::set_var("GIT_SSH_COMMAND", &ssh);
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let env = common::env().await;
        for address in [format!("http://127.0.0.1:{port}/rules.git"), "ssh://git@127.0.0.1/rules.git".to_string()] {
            let (status, body) = env.call("POST", "/api/rules/repo", Some(json!({"address": address}))).await;
            assert_eq!(status, 400, "{body}");
        }
    });
    assert!(!asked.exists(), "a password program was started");
    assert!(std::fs::read_to_string(&ssh_args).unwrap().contains("BatchMode=yes"), "ssh may ask");
}
