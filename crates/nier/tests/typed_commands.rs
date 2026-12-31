//! Commands typed in a terminal, where only `nier.env` holds the settings of this machine.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A manifest whose build is the first folder of the path, newer only under `/newer`, whose archive never comes.
fn feed() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap();
            let path = String::from_utf8_lossy(&request[..read]).split_whitespace().nth(1).unwrap_or_default().to_string();
            seen.lock().unwrap().push(path.clone());
            if path.ends_with(".tar.gz") {
                held.push(stream);
                continue;
            }
            let build = path.split('/').nth(1).unwrap_or_default();
            let time: i64 = if build == "newer" { 9_999_999_999 } else { 0 };
            let body = format!(r#"{{"build":"{build}","commit":"c","subject":"s","sha256":"0","committed_at":{time}}}"#);
            let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    (address, asked)
}

/// Nothing of this process's environment: a test may run inside a Nier conversation.
fn nier(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nier"));
    command.args(args).env_clear().env("HOME", home).env("PATH", "/usr/bin:/bin").env("XDG_RUNTIME_DIR", home.join("run"));
    command.current_dir(home).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(mut command: Command) -> (bool, String) {
    let mut child = Running(command.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "{command:?} did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut printed = String::new();
    child.0.stdout.take().unwrap().read_to_string(&mut printed).unwrap();
    child.0.stderr.take().unwrap().read_to_string(&mut printed).unwrap();
    (status.success(), printed)
}

fn settings(home: &Path, text: impl AsRef<[u8]>) {
    let folder = home.join(".config/nier");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("nier.env"), text).unwrap();
}

#[test]
fn update_reads_its_address_from_nier_env_and_a_variable_already_set_wins() {
    let home = tempfile::tempdir().unwrap();
    let (address, asked) = feed();

    let (ok, printed) = run(nier(home.path(), &["update", "check"]));
    assert!(!ok && printed.contains("NIER_UPDATE_URL is not set: this machine does not update itself"), "{printed}");

    settings(home.path(), format!("# feed\nNIER_UPDATE_URL=\"http://{address}/from-file\"\n"));
    let (ok, printed) = run(nier(home.path(), &["update", "check"]));
    assert!(ok && printed.contains(r#""latest":"from-file""#), "{printed}");

    let mut command = nier(home.path(), &["update", "check"]);
    command.env("NIER_UPDATE_URL", format!("http://{address}/from-environment"));
    let (ok, printed) = run(command);
    assert!(ok && printed.contains(r#""latest":"from-environment""#), "{printed}");

    asked.lock().unwrap().clear();
    let (ok, printed) = run(nier(home.path(), &["update", "apply"]));
    assert!(ok, "{printed}");
    assert_eq!(asked.lock().unwrap().len(), 1, "{printed}");
}

#[test]
fn a_nier_env_that_cannot_be_read_is_an_error_that_shows_no_value() {
    let home = tempfile::tempdir().unwrap();
    settings(home.path(), b"NIER_UPDATE_URL=https://secretvalue\xff\n");
    let (ok, printed) = run(nier(home.path(), &["update", "check"]));
    assert!(!ok && printed.contains("cannot read") && printed.contains("nier.env"), "{printed}");
    assert!(!printed.contains("secretvalue"), "{printed}");

    let (_, printed) = run(nier(home.path(), &["hook", "permission"]));
    assert!(printed.contains("deny") && !printed.contains("nier.env"), "{printed}");
}

#[test]
fn a_killed_apply_leaves_no_lock() {
    let home = tempfile::tempdir().unwrap();
    let (address, asked) = feed();
    settings(home.path(), format!("NIER_UPDATE_URL=http://{address}/newer\nNIER_HTTP={address}\n"));

    let first = Running(nier(home.path(), &["update", "apply"]).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !asked.lock().unwrap().iter().any(|p| p.ends_with(".tar.gz")) {
        assert!(Instant::now() < deadline, "the archive was never asked for");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (ok, printed) = run(nier(home.path(), &["update", "apply"]));
    assert!(!ok && printed.contains("an update is already running"), "{printed}");

    drop(first);
    let lock = std::fs::File::open(home.path().join(".local/lib/nier/update.lock")).unwrap();
    lock.try_lock().unwrap();
}

#[test]
fn every_typed_command_reads_the_port_and_database_from_nier_env() {
    let (address, asked) = feed();
    let cases: &[(&[&str], &str)] = &[
        (&["topics"], "/api/topics"),
        (&["open", "x"], "/api/topics/open"),
        (&["sort", "propose"], "/api/sort/propose"),
        (&["agent-key", "list"], "database"),
        (&["migrate", "--dry-run"], "database"),
        (&["export", "--topic", "1", "--out", "out.tar"], "elsewhere.db does not exist"),
        (&["import", "in.tar"], "address"),
        (&["mirror", "push"], "elsewhere.json is absent"),
    ];
    for (args, expected) in cases {
        let home = tempfile::tempdir().unwrap();
        let (db, token) = (home.path().join("elsewhere.db"), home.path().join("token"));
        std::fs::write(&token, "t").unwrap();
        std::fs::write(home.path().join("in.tar"), "").unwrap();
        settings(home.path(), format!("NIER_HTTP={address}\nNIER_DB={}\nNIER_CLIENT_TOKEN={}\nNIER_MIRROR_CONFIG={}\n", db.display(), token.display(), home.path().join("elsewhere.json").display()));
        asked.lock().unwrap().clear();
        let (_, printed) = run(nier(home.path(), args));
        match *expected {
            path if path.starts_with('/') => assert_eq!(*asked.lock().unwrap(), [path], "{args:?}: {printed}"),
            "database" => assert!(db.exists() && !home.path().join(".local/share/nier/nier.db").exists(), "{args:?}: {printed}"),
            "address" => assert!(printed.contains(&format!("something answers on {address}")), "{args:?}: {printed}"),
            said => assert!(printed.contains(said), "{args:?}: {printed}"),
        }
    }
}
