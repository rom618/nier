//! `install-macos.sh` with a fake `uname`, `sw_vers` and `curl`, on a release whose `nier` notes what it is told.
#![cfg(unix)]

mod common;

use common::{fake_program, sh_path};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const ARCHIVE: &str = "nier-macos-aarch64.tar.gz";

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let machine = Self { dir };
        let (tools, package) = (machine.at("tools"), machine.at("package"));
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::create_dir_all(&package).unwrap();
        fake_program(&tools, "uname", "[ \"$1\" = -s ] && { echo Darwin; exit; }\necho ${FAKE_ARCH:-arm64}");
        fake_program(&tools, "sw_vers", "echo ${FAKE_VERSION:-15.1}");
        // The feed is the folder of the release: the last word is the address, its end the file.
        fake_program(&tools, "curl", &format!("echo \"$4\" >> {asked}\ncp {from}/\"${{4##*/}}\" \"$3\"", asked = sh_path(&machine.at("asked")), from = sh_path(machine.dir.path())));
        fake_program(&package, "nier", &format!("printf '%s\\n' \"$@\" > {}", sh_path(&machine.at("told"))));
        assert!(Command::new("tar").arg("-C").arg(&package).arg("-czf").arg(machine.at(ARCHIVE)).arg(".").status().unwrap().success());
        let sum = Command::new("shasum").args(["-a", "256"]).arg(machine.at(ARCHIVE)).output().unwrap();
        std::fs::write(machine.at(&format!("{ARCHIVE}.sha256")), sum.stdout).unwrap();
        machine
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn run(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install-macos.sh");
        let path = format!("{}:{}", self.at("tools").display(), std::env::var("PATH").unwrap());
        Command::new("bash").arg(script).args(args).env("PATH", path).envs(vars.iter().copied()).stdin(Stdio::null()).output().unwrap()
    }

    /// The words `nier` was run with, the folder of the release replaced by `DIR`.
    fn told(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.at("told")).unwrap_or_default();
        text.lines().map(|l| if l.ends_with("/package") { "DIR".to_string() } else { l.to_string() }).collect()
    }
}

#[test]
fn the_release_is_downloaded_checked_and_installed_with_the_options_given() {
    let m = Machine::new();
    let out = m.run(&[], &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(m.told(), ["setup", "install", "--from", "DIR"]);
    let feed = "https://github.com/rom618/nier/releases/download/latest-macos";
    assert_eq!(std::fs::read_to_string(m.at("asked")).unwrap(), format!("{feed}/{ARCHIVE}\n{feed}/{ARCHIVE}.sha256\n"));
    let out = m.run(&["--url", "http://h/f/", "--no-desktop", "--dry-run"], &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(m.told(), ["setup", "install", "--from", "DIR", "--update-url", "http://h/f", "--no-desktop", "--dry-run"]);
    let out = m.run(&["--archive", m.at(ARCHIVE).to_str().unwrap(), "--mcp"], &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(m.told(), ["setup", "install", "--from", "DIR", "--mcp"]);
}

#[test]
fn a_wrong_sum_another_machine_or_an_old_system_installs_nothing() {
    let m = Machine::new();
    let refused = |args: &[&str], vars: &[(&str, &str)], says: &str| {
        let out = m.run(args, vars);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(says), "{args:?} {vars:?}: {err}");
        assert!(m.told().is_empty());
    };
    refused(&[], &[("FAKE_ARCH", "x86_64")], "Apple silicon");
    refused(&[], &[("FAKE_VERSION", "12.7")], "macOS 13 or later (found 12.7)");
    refused(&["--what"], &[], "unknown option --what");
    refused(&["--archive"], &[], "--archive needs a value");
    std::fs::write(m.at(&format!("{ARCHIVE}.sha256")), format!("{}  {ARCHIVE}\n", "0".repeat(64))).unwrap();
    refused(&[], &[], "sha256 mismatch");
}
