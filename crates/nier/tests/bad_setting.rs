use nier::config::BAD_SETTING_EXIT;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const UNIT: &str = include_str!("../../../deploy/nier.service");

fn serve_with(setting: &str, value: &str) -> (Option<i32>, String) {
    let home = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nier"));
    cmd.arg("serve").env("HOME", home.path()).env("USERPROFILE", home.path()).env("NIER_DB", home.path().join("nier.db")).env("NIER_HTTP", "127.0.0.1:0").env("NIER_SOCKET", home.path().join("nier.sock"));
    for name in ["NIER_USAGE", "NIER_READER_REPOS", "NIER_PERMISSION_JUDGE", "NIER_CCFLARE_URL", "NIER_METER_URL"] {
        cmd.env_remove(name);
    }
    let mut child = cmd.env(setting, value).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    // A setting that is accepted leaves Nier serving: the test must end all the same.
    let until = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    (out.status.code(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn a_bad_setting_ends_with_one_plain_line_and_its_own_exit_code() {
    let secret = "sk-test-0123456789abcdef";
    for (setting, value, said) in [
        ("NIER_USAGE", secret, "meter, ccflare, or unset for none"),
        ("NIER_USAGE", "ccflare", "NIER_CCFLARE_URL is required"),
        ("NIER_PERMISSION_JUDGE", secret, "nier (default) or external"),
        ("NIER_READER_REPOS", secret, "name=path:kind"),
        ("NIER_READER_REPOS", "notes=/srv/notes:wiki", "packages, docs or nier"),
        ("NIER_HTTP", secret, "host:port"),
        ("NIER_HTTP", "127.0.0.1", "host:port"),
        ("NIER_HTTP", "127.0.0.1:99999", "host:port"),
        ("NIER_HTTP", "999.0.0.1:7340", "host:port"),
        ("NIER_RULES_REPO", "https://me:sk-test-0123456789abcdef@127.0.0.1:1/rules.git", "git's own sign-in"),
        ("NIER_RULES_REPO", "http:///me:sk-test-0123456789abcdef@127.0.0.1:1/rules.git", "git's own sign-in"),
        ("NIER_RULES_REPO", "https://127.0.0.1:1/rules.git?private_token=sk-test-0123456789abcdef", "git's own sign-in"),
    ] {
        let (code, err) = serve_with(setting, value);
        assert_eq!(code, Some(BAD_SETTING_EXIT), "{setting}: {err}");
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(err.starts_with(&format!("nier: bad setting {setting}: ")) && err.contains(said), "{err}");
        assert!(!err.contains(secret), "{err}");
    }
}

#[test]
fn systemd_does_not_restart_on_a_bad_setting() {
    let line = format!("RestartPreventExitStatus={BAD_SETTING_EXIT}");
    assert!(UNIT.lines().any(|l| l == line), "{line} is not in deploy/nier.service");
}
