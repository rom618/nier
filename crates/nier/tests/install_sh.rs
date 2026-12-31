// `install.sh` installs on Linux (GNU tools, systemd); a Mac gets an installer and tests of its own.
#![cfg(target_os = "linux")]
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const URL_LATEST: &str = "https://github.com/rom618/nier/releases/download/latest";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Out {
    code: Option<i32>,
    out: String,
    err: String,
}

struct Env {
    root: tempfile::TempDir,
    home: PathBuf,
    fakebin: PathBuf,
}

impl Env {
    fn new(build: &str) -> Option<Env> {
        if !Path::new("/usr/bin/tmux").exists() || !Path::new("/usr/bin/curl").exists() {
            eprintln!("skipped: install.sh needs /usr/bin/tmux and /usr/bin/curl");
            return None;
        }
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let fakebin = root.path().join("fakebin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(root.path().join("run")).unwrap();
        std::fs::write(home.join(".claude.json"), "{\n  \"projects\": {}\n}\n").unwrap();
        let env = Env { root, home, fakebin };
        env.fake(
            "systemctl",
            r#"d="$(dirname "$HOME")"
echo "systemctl $*" >> "$d/calls.log"
mkdir -p "$d/sysd"
for last; do :; done
case "$2" in enable|daemon-reload|restart) echo "systemctl $2 $(readlink /proc/self/fd/0)" >> "$d/stdin.log" ;; esac
case "$2" in
  is-enabled) if [ -e "$d/sysd/masked-$last" ]; then echo masked; exit 1; fi; if [ -e "$d/sysd/enabled-$last" ]; then echo enabled; exit 0; fi; echo disabled; exit 1 ;;
  is-active) [ -e "$d/sysd/active-$last" ]; exit $? ;;
  enable)
    touch "$d/sysd/enabled-$last" "$d/sysd/active-$last"
    mkdir -p "$HOME/.config/systemd/user/default.target.wants"
    ln -sfn "$(readlink -f "$HOME/.config/systemd/user/$last")" "$HOME/.config/systemd/user/default.target.wants/$last" ;;
  stop) shift 2; for u; do rm -f "$d/sysd/active-$u"; done ;;
  disable)
    shift 2
    for u; do
      rm -f "$d/sysd/enabled-$u" "$HOME"/.config/systemd/user/*.wants/"$u"
      if [ -L "$HOME/.config/systemd/user/$u" ]; then rm "$HOME/.config/systemd/user/$u"; fi
    done ;;
esac
exit 0"#,
        );
        env.fake("getconf", "echo 'glibc 2.43'");
        env.fake("loginctl", "echo Linger=yes");
        env.fake("uname", "case \"$1\" in -m) echo x86_64 ;; *) echo Linux ;; esac");
        env.fake("curl", &format!("echo '{{\"ok\":true,\"build\":\"{build}\"}}'"));
        script(
            &env.home.join(".local/bin/claude"),
            r#"d="$(dirname "$HOME")"
echo "claude $*" >> "$d/calls.log"
echo "claude $1 $2 $(readlink /proc/self/fd/0)" >> "$d/stdin.log"
case "$1 $2" in
  "mcp get") if [ -e "$d/mcp-registered" ]; then printf 'nier:\n  Scope: User config\n  Type: stdio\n  Command: %s/.local/bin/nier\n  Args: mcp\n' "$HOME"; exit 0; fi; exit 1 ;;
  "mcp add") touch "$d/mcp-registered" ;;
  "mcp remove") rm -f "$d/mcp-registered" ;;
esac
exit 0"#,
        );
        Some(env)
    }

    fn fake(&self, name: &str, body: &str) {
        script(&self.fakebin.join(name), body);
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.home.join(rel)
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.path().join("calls.log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn stdin_log(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.path().join("stdin.log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn mutating_systemctl(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|l| l.strip_prefix("systemctl ").map(String::from))
            .filter(|l| !l.contains("show-environment") && !l.contains(" is-enabled ") && !l.contains(" is-active "))
            .collect()
    }

    fn tarball(&self, build: &str) -> PathBuf {
        self.pack(build, None)
    }

    /// An archive that names its own updates, and the `install.sh` unpacked beside its `UPDATE_URL`.
    fn own_build(&self, build: &str, updates: &str) -> (PathBuf, PathBuf) {
        let tar = self.pack(build, Some(updates));
        (tar, self.root.path().join(format!("src-{build}/install.sh")))
    }

    fn pack(&self, build: &str, updates: Option<&str>) -> PathBuf {
        let src = self.root.path().join(format!("src-{build}"));
        std::fs::create_dir_all(src.join("web")).unwrap();
        std::fs::create_dir_all(src.join("deploy")).unwrap();
        std::fs::create_dir_all(src.join("desktop/icons")).unwrap();
        for e in std::fs::read_dir(repo().join("deploy")).unwrap().flatten().filter(|e| e.path().is_file()) {
            std::fs::copy(e.path(), src.join("deploy").join(e.file_name())).unwrap();
        }
        std::fs::copy(repo().join("client/deploy/nier.desktop"), src.join("desktop/nier.desktop")).unwrap();
        for s in [32, 64, 128, 256, 512] {
            std::fs::write(src.join(format!("desktop/icons/{s}.png")), format!("icon {s}")).unwrap();
        }
        std::fs::write(src.join("web/index.html"), "x").unwrap();
        std::fs::write(src.join("nier-client"), format!("client {build}")).unwrap();
        std::fs::write(src.join("BUILD"), format!("{build}\n")).unwrap();
        if let Some(updates) = updates {
            std::fs::write(src.join("UPDATE_URL"), format!("{updates}\n")).unwrap();
            std::fs::copy(repo().join("install.sh"), src.join("install.sh")).unwrap();
        }
        script(
            &src.join("nier"),
            &r#"d="$(dirname "$HOME")"
case "$1" in
  --help) echo usage; exit 0 ;;
  update) echo "nier update $(readlink /proc/self/fd/0)" >> "$d/stdin.log"; echo '{"current":"@BUILD@","latest":"@BUILD@","available":false}'; exit 0 ;;
  migrate)
    echo "nier migrate $(readlink /proc/self/fd/0)" >> "$d/stdin.log"
    echo "nier $* topics=$NIER_TOPICS scratch=$NIER_SCRATCH repos=$NIER_REPOS json=$NIER_CLAUDE_JSON db=$NIER_DB" >> "$d/calls.log"
    if [ -e "$d/claude-running" ]; then echo "TRUST refused: 1 claude process(es) running (pid 4242); quit them all, then run nier migrate trust"; exit 1; fi
    printf '{\n  "projects": {\n    "%s": {\n      "hasTrustDialogAccepted": true\n    },\n    "%s": {\n      "hasTrustDialogAccepted": true\n    },\n    "%s": {\n      "hasTrustDialogAccepted": true\n    }\n  }\n}\n' "$NIER_TOPICS" "$NIER_SCRATCH" "$NIER_REPOS" > "$NIER_CLAUDE_JSON"
    exit 0 ;;
esac
exit 2"#
                .replace("@BUILD@", build),
        );
        let out = self.root.path().join(format!("release-{build}"));
        std::fs::create_dir_all(&out).unwrap();
        let tar = out.join("nier-linux-x86_64.tar.gz");
        assert!(Command::new("tar").arg("-czf").arg(&tar).arg("-C").arg(&src).arg(".").status().unwrap().success());
        let sum = hex::encode(Sha256::digest(std::fs::read(&tar).unwrap()));
        std::fs::write(out.join("nier-linux-x86_64.tar.gz.sha256"), format!("{sum}  nier-linux-x86_64.tar.gz\n")).unwrap();
        tar
    }

    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Out {
        self.run_script(&repo().join("install.sh"), args, extra)
    }

    fn without_system_dirs_in_unit_path(&self) -> PathBuf {
        let copy = self.root.path().join("install-private-path.sh");
        let text = std::fs::read_to_string(repo().join("install.sh")).unwrap();
        let line = "UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin:/usr/local/bin:/usr/bin";
        assert!(text.contains(line));
        std::fs::write(&copy, text.replace(line, "UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin")).unwrap();
        copy
    }

    fn run_script(&self, script: &Path, args: &[&str], extra: &[(&str, &str)]) -> Out {
        let path = format!("{}:/usr/bin:/bin", self.fakebin.display());
        let mut cmd = Command::new("bash");
        cmd.arg(script).args(args).current_dir(self.root.path()).env_clear().stdin(Stdio::piped());
        cmd.env("HOME", &self.home).env("PATH", path).env("USER", "tester").env("XDG_RUNTIME_DIR", self.root.path().join("run"));
        for (k, v) in extra {
            cmd.env(k, v);
        }
        let o = cmd.output().unwrap();
        Out { code: o.status.code(), out: String::from_utf8_lossy(&o.stdout).into_owned(), err: String::from_utf8_lossy(&o.stderr).into_owned() }
    }

    fn leftovers(&self) -> Vec<String> {
        std::fs::read_dir(self.root.path().join("run")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }
}

fn fingerprint(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let md = std::fs::symlink_metadata(&p).unwrap();
            if md.file_type().is_symlink() {
                out.insert(rel, format!("link -> {}", std::fs::read_link(&p).unwrap().display()));
            } else if md.is_dir() {
                out.insert(rel, format!("dir {:o} {}.{}", md.mode(), md.mtime(), md.mtime_nsec()));
                walk(base, &p, out);
            } else {
                out.insert(rel, format!("file {:o} {}.{} {}", md.mode(), md.mtime(), md.mtime_nsec(), hex::encode(Sha256::digest(std::fs::read(&p).unwrap()))));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn link_target(p: &Path) -> String {
    std::fs::read_link(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).to_string_lossy().into_owned()
}

fn install_args<'a>(tar: &'a str) -> Vec<&'a str> {
    vec!["--yes", "--tarball", tar]
}

const SCREEN: [(&str, &str); 1] = [("DISPLAY", ":0")];

#[test]
fn uc_install_1_a_new_machine_gets_the_release_units_env_trust_launcher_and_mcp() {
    let Some(env) = Env::new("b1b1b1b1b1b1") else { return };
    let tar = env.tarball("b1b1b1b1b1b1");
    let tar = tar.to_str().unwrap();
    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("release: b1b1b1b1b1b1") && o.out.contains("updates: latest (default)") && !o.out.contains("profile") && o.out.trim_end().ends_with("done"), "{}", o.out);

    let lib = env.path(".local/lib/nier");
    assert_eq!(link_target(&lib.join("current")), "releases/b1b1b1b1b1b1");
    assert!(lib.join("releases/b1b1b1b1b1b1/nier").is_file() && lib.join("releases/b1b1b1b1b1b1/web/index.html").is_file());
    assert_eq!(std::fs::read_to_string(lib.join("nier-client")).unwrap(), "client b1b1b1b1b1b1");
    assert_eq!(std::fs::metadata(lib.join("nier-client")).unwrap().permissions().mode() & 0o777, 0o755);
    assert!(!lib.join("releases/b1b1b1b1b1b1.tmp").exists() && !lib.join("current.new").exists());
    assert_eq!(link_target(&env.path(".local/bin/nier")), lib.join("current/nier").to_string_lossy());
    assert_eq!(link_target(&env.path(".local/bin/nier-client")), lib.join("nier-client").to_string_lossy());

    let envfile = env.path(".config/nier/nier.env");
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), format!("NIER_UPDATE_URL={URL_LATEST}\n"));
    assert_eq!(std::fs::metadata(&envfile).unwrap().permissions().mode() & 0o777, 0o600);

    for u in ["nier.service", "nier-tmux.service", "nier-health.service", "nier-health.timer", "nier-update.service"] {
        assert_eq!(link_target(&env.path(&format!(".config/systemd/user/{u}"))), lib.join("current/deploy").join(u).to_string_lossy(), "{u}");
    }
    assert!(!env.path(".config/systemd/user/nier-mirror-push.timer").exists());
    assert_eq!(
        env.mutating_systemctl(),
        vec!["--user daemon-reload", "--user enable --now nier-tmux.service", "--user enable --now nier.service", "--user enable --now nier-health.timer"]
    );

    let trust = env.calls().into_iter().find(|l| l.starts_with("nier migrate trust")).expect("trust was not run");
    let home = env.home.display();
    assert!(trust.contains(&format!("topics={home}/.local/share/nier/topics scratch={home}/.cache/nier/topics repos={home}/.cache/nier/repos json={home}/.claude.json")), "{trust}");
    assert!(!trust.contains(&format!("db={home}/.local")), "the trust command must not open the real database: {trust}");
    assert!(std::fs::read_to_string(env.path(".claude.json")).unwrap().contains("hasTrustDialogAccepted"));
    assert!(env.calls().contains(&format!("claude mcp add -s user nier -- {home}/.local/bin/nier mcp")));

    let launcher = std::fs::read_to_string(env.path(".local/share/applications/nier-client.desktop")).unwrap();
    assert!(launcher.contains(&format!("Exec={home}/.local/bin/nier-client")) && launcher.contains("Icon=nier"), "{launcher}");
    for s in [32, 64, 128, 256, 512] {
        assert_eq!(link_target(&env.path(&format!(".local/share/icons/hicolor/{s}x{s}/apps/nier.png"))), lib.join(format!("current/desktop/icons/{s}.png")).to_string_lossy());
    }
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());
}

#[test]
fn uc_install_10_enable_links_in_wants_directories_point_at_the_unit_in_the_user_directory() {
    let Some(env) = Env::new("c1c1c1c1c1c1") else { return };
    let tar = env.tarball("c1c1c1c1c1c1");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    let units = env.path(".config/systemd/user");
    for u in ["nier.service", "nier-tmux.service", "nier-health.timer"] {
        assert_eq!(link_target(&units.join("default.target.wants").join(u)), units.join(u).to_string_lossy(), "{u}");
    }

    let wants = units.join("default.target.wants/nier.service");
    std::fs::remove_file(&wants).unwrap();
    std::os::unix::fs::symlink(env.path(".local/lib/nier/releases/gone/deploy/nier.service"), &wants).unwrap();
    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(link_target(&wants), units.join("nier.service").to_string_lossy());
}

#[test]
fn uc_install_10_enable_links_are_repointed_when_the_home_is_behind_a_link() {
    let Some(env) = Env::new("d9d9d9d9d9d9") else { return };
    let real = env.home.with_file_name("elsewhere");
    std::fs::rename(&env.home, &real).unwrap();
    std::os::unix::fs::symlink(&real, &env.home).unwrap();
    let tar = env.tarball("d9d9d9d9d9d9");
    assert_eq!(env.run(&install_args(tar.to_str().unwrap()), &SCREEN).code, Some(0));
    let units = env.path(".config/systemd/user");
    assert_eq!(link_target(&units.join("default.target.wants/nier.service")), units.join("nier.service").to_string_lossy());
}

#[test]
fn uc_install_11_children_never_read_the_script_stdin() {
    let Some(env) = Env::new("c2c2c2c2c2c2") else { return };
    let tar = env.tarball("c2c2c2c2c2c2");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    assert_eq!(env.run(&["--yes"], &SCREEN).code, Some(0));
    let log = env.stdin_log();
    for what in ["claude mcp add", "nier migrate", "nier update", "systemctl enable", "systemctl daemon-reload"] {
        assert!(log.iter().any(|l| l.starts_with(what)), "{what} not seen: {log:?}");
    }
    let bad: Vec<&String> = log.iter().filter(|l| !l.ends_with("/dev/null")).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn uc_install_12_a_truncated_download_runs_nothing() {
    let Some(env) = Env::new("c3c3c3c3c3c3") else { return };
    let tar = env.tarball("c3c3c3c3c3c3");
    let tar = tar.to_str().unwrap();
    let text = std::fs::read_to_string(repo().join("install.sh")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.last(), Some(&"main \"$@\""));
    let before = fingerprint(&env.home);
    let mut cuts: Vec<usize> = (10..lines.len()).step_by(20).collect();
    cuts.push(lines.len() - 1);
    for n in cuts {
        let part = env.root.path().join("partial.sh");
        std::fs::write(&part, lines[..n].join("\n")).unwrap();
        let o = env.run_script(&part, &["--dry-run", "--yes", "--tarball", tar], &SCREEN);
        assert!(o.out.is_empty(), "first {n} lines printed: {}", o.out);
        assert!(env.calls().is_empty(), "first {n} lines ran: {:?}", env.calls());
        assert_eq!(fingerprint(&env.home), before, "first {n} lines");
    }
}

fn backed_up(env: &Env, suffix: &str) -> Vec<String> {
    let base = env.path(".local/state/nier/install-backup");
    if !base.exists() {
        return Vec::new();
    }
    fingerprint(&base).into_iter().filter(|(k, v)| k.ends_with(suffix) && v.starts_with("file")).map(|(k, _)| std::fs::read_to_string(base.join(k)).unwrap()).collect()
}

#[test]
fn uc_install_13_a_launcher_or_icon_that_is_not_ours_is_saved_before_it_is_replaced_and_removal_only_takes_ours() {
    let Some(env) = Env::new("c4c4c4c4c4c4") else { return };
    let tar = env.tarball("c4c4c4c4c4c4");
    let tar = tar.to_str().unwrap();
    let launcher = env.path(".local/share/applications/nier-client.desktop");
    let icon = env.path(".local/share/icons/hicolor/32x32/apps/nier.png");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::create_dir_all(icon.parent().unwrap()).unwrap();
    std::fs::write(&launcher, "[Desktop Entry]\nName=Mine\n").unwrap();
    std::fs::write(&icon, "my icon").unwrap();

    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(backed_up(&env, "nier-client.desktop"), vec!["[Desktop Entry]\nName=Mine\n"]);
    assert_eq!(backed_up(&env, "32x32/apps/nier.png"), vec!["my icon"]);
    assert!(std::fs::read_to_string(&launcher).unwrap().contains("X-Nier-Installer=1"));
    assert!(icon.is_symlink());

    let o = env.run(&["--yes", "--no-desktop"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!launcher.exists() && !icon.exists());
    assert!(backed_up(&env, "nier-client.desktop").iter().any(|c| c.contains("X-Nier-Installer=1")));

    std::fs::write(&launcher, "[Desktop Entry]\nName=Other\n").unwrap();
    let o = env.run(&["--yes", "--no-desktop"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&launcher).unwrap(), "[Desktop Entry]\nName=Other\n");
    assert!(o.out.contains("note: ") && o.out.contains("is not the launcher Nier installed: left as is"), "{}", o.out);
}

#[test]
fn uc_install_2_a_second_run_writes_nothing_and_calls_nothing_that_changes() {
    let Some(env) = Env::new("b2b2b2b2b2b2") else { return };
    let tar = env.tarball("b2b2b2b2b2b2");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    let calls = env.calls().len();
    let before = fingerprint(&env.home);

    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("installed: release b2b2b2b2b2b2") && o.out.contains("updates: latest (from NIER_UPDATE_URL)"), "{}", o.out);
    for word in ["link ", "write ", "run ", "install "] {
        assert!(!o.out.lines().any(|l| l.starts_with(word)), "{word}: {}", o.out);
    }
    let after: Vec<String> = env.calls().split_off(calls);
    assert!(after.iter().all(|l| !l.starts_with("nier migrate") && !l.starts_with("claude mcp add") && !l.contains("daemon-reload") && !l.contains(" enable ") && !l.contains("restart")), "{after:?}");
    assert!(!env.path(".local/state/nier").exists());
}

#[test]
fn uc_install_3_dry_run_asks_and_checks_but_writes_nothing() {
    let Some(env) = Env::new("b3b3b3b3b3b3") else { return };
    let tar = env.tarball("b3b3b3b3b3b3");
    let tar = tar.to_str().unwrap();
    let before = fingerprint(&env.home);
    let o = env.run(&["--dry-run", "--yes", "--tarball", tar], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("release: b3b3b3b3b3b3") && o.out.contains("would: install release b3b3b3b3b3b3") && o.out.contains("would: link ") && o.out.contains("would: run nier migrate trust"), "{}", o.out);
    assert!(o.out.trim_end().ends_with("dry run, nothing changed"), "{}", o.out);
    assert!(env.mutating_systemctl().is_empty(), "{:?}", env.mutating_systemctl());
    assert!(!env.calls().iter().any(|l| l.starts_with("claude mcp add") || l.starts_with("nier migrate")));
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());

    let refused = env.run(&["--tarball", tar], &SCREEN);
    assert_eq!(refused.code, Some(1));
    assert!(refused.err.contains("stdin is not a terminal") && refused.err.contains("--yes"), "{}", refused.err);
}

#[test]
fn uc_install_4_units_copies_and_broken_links_become_links_and_a_different_copy_is_saved() {
    let Some(env) = Env::new("b4b4b4b4b4b4") else { return };
    let tar = env.tarball("b4b4b4b4b4b4");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    let units = env.path(".config/systemd/user");
    let deploy = env.path(".local/lib/nier/current/deploy");
    std::fs::remove_file(units.join("nier.service")).unwrap();
    std::fs::copy(deploy.join("nier.service"), units.join("nier.service")).unwrap();
    std::fs::remove_file(units.join("nier-tmux.service")).unwrap();
    std::fs::write(units.join("nier-tmux.service"), "[Service]\n# local change\n").unwrap();
    std::fs::remove_file(units.join("nier-health.service")).unwrap();
    std::os::unix::fs::symlink(env.path(".local/lib/nier/releases/gone/deploy/nier-health.service"), units.join("nier-health.service")).unwrap();
    std::fs::remove_file(units.join("nier-update.service")).unwrap();
    std::fs::write(units.join("nier-own-backup.service"), "[Service]\n").unwrap();
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    for u in ["nier.service", "nier-tmux.service", "nier-health.service", "nier-update.service"] {
        assert_eq!(link_target(&units.join(u)), deploy.join(u).to_string_lossy(), "{u}");
    }
    assert!(o.out.contains("nier.service") && o.out.contains("(replaces an identical copy)") && o.out.contains("(was a broken link to releases/gone/deploy/nier-health.service)"), "{}", o.out);
    assert!(o.out.contains("note: your previous nier-tmux.service is in ") && o.out.contains("systemctl --user edit nier-tmux"), "{}", o.out);
    let backups: Vec<String> = fingerprint(&env.path(".local/state/nier/install-backup")).into_keys().filter(|k| k.contains("nier")).collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(backups[0].ends_with(".config/systemd/user/nier-tmux.service"), "{backups:?}");
    let saved = env.path(&format!(".local/state/nier/install-backup/{}", backups[0]));
    assert_eq!(std::fs::read_to_string(saved).unwrap(), "[Service]\n# local change\n");
    assert_eq!(std::fs::read_to_string(units.join("nier-own-backup.service")).unwrap(), "[Service]\n");
    assert_eq!(env.mutating_systemctl().split_off(applied), vec!["--user daemon-reload"]);
}

#[test]
fn uc_install_5_an_installed_nier_env_keeps_every_line_on_an_update() {
    let Some(env) = Env::new("b5b5b5b5b5b5") else { return };
    let tar = env.tarball("b5b5b5b5b5b5");
    let tar = tar.to_str().unwrap();
    let old = "NIER_USAGE=ccflare\nNIER_CCFLARE_URL=https://old.test\nNIER_CCFLARE_KEY_COMMAND=keytool print key\nNIER_PERMISSION_JUDGE=external\n# kept\nNIER_RETIRED_SETTING=on\nRUST_LOG=debug\nNIER_UPDATE_URL=https://feed.test/x\n";
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, old).unwrap();
    std::fs::set_permissions(&envfile, std::fs::Permissions::from_mode(0o600)).unwrap();
    let before = fingerprint(&env.path(".config/nier"));

    let installed = env.run(&install_args(tar), &SCREEN);
    let variables = [("NIER_CCFLARE_URL", "https://new.test"), ("NIER_PERMISSION_JUDGE", "nier"), ("DISPLAY", ":0")];
    for o in [&installed, &env.run(&["--yes"], &SCREEN), &env.run(&["--yes"], &variables)] {
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        assert_eq!(fingerprint(&env.path(".config/nier")), before);
        assert!(!o.out.contains("\nnier.env: ") && !o.out.contains("no usage"), "{}", o.out);
        assert!(!o.out.contains("new.test") && !o.out.contains("old.test"), "values must not be printed: {}", o.out);
    }
}

#[test]
fn uc_install_5_a_nier_env_without_the_update_url_gains_only_that_line_and_is_saved_first() {
    let Some(env) = Env::new("b5b5b5b5b5b5") else { return };
    let tar = env.tarball("b5b5b5b5b5b5");
    let original = "RUST_LOG=debug\n# kept\nNIER_METER_URL=https://old.test\nNIER_USAGE=meter";
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, original).unwrap();

    let o = env.run(&install_args(tar.to_str().unwrap()), &[("NIER_METER_URL", "https://new.test"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), format!("{original}\nNIER_UPDATE_URL={URL_LATEST}\n"));
    assert_eq!(std::fs::metadata(&envfile).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(o.out.contains("note: NIER_METER_URL in the environment differs from ~/.config/nier/nier.env: kept the file's value") && o.out.contains("nier.env: add NIER_UPDATE_URL\n"), "{}", o.out);
    assert_eq!(backed_up(&env, ".config/nier/nier.env"), vec![original]);
}

#[test]
fn uc_install_14_a_variable_fills_a_missing_key_and_never_replaces_a_value_nier_env_has() {
    let Some(env) = Env::new("c5c5c5c5c5c5") else { return };
    let tar = env.tarball("c5c5c5c5c5c5");
    let tar = tar.to_str().unwrap();
    let given = [("NIER_SIGNIN_USER", "sam"), ("NIER_DOCS_REPOS", "~/notes:/srv/docs"), ("NIER_WORKER_TOKEN", "secret"), ("NIER_SOCKET", "/run/other.sock"), ("DISPLAY", ":0")];
    assert_eq!(env.run(&install_args(tar), &given).code, Some(0));
    let envfile = env.path(".config/nier/nier.env");
    let kept = std::fs::read_to_string(&envfile).unwrap();
    assert_eq!(kept, format!("NIER_SIGNIN_USER=sam\nNIER_DOCS_REPOS={}/notes:/srv/docs\nNIER_UPDATE_URL={URL_LATEST}\n", env.home.display()));

    let o = env.run(&["--yes"], &[("NIER_UPDATE_URL", "https://other.test/x"), ("NIER_SIGNIN_USER", "sam"), ("NIER_DOCS_REPOS", "/srv/other"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), kept);
    assert!(o.out.contains("note: NIER_UPDATE_URL in the environment differs") && o.out.contains("note: NIER_DOCS_REPOS in the environment differs") && !o.out.contains("NIER_SIGNIN_USER in the environment"), "{}", o.out);

    let o = env.run(&["--yes", "--channel", "stable"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(std::fs::read_to_string(&envfile).unwrap().contains("NIER_UPDATE_URL=https://github.com/rom618/nier/releases/latest/download\n"));
}

#[test]
fn uc_install_15_a_unit_the_user_disabled_or_masked_is_not_enabled_again() {
    let Some(env) = Env::new("c6c6c6c6c6c6") else { return };
    let tar = env.tarball("c6c6c6c6c6c6");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    let sysd = env.root.path().join("sysd");
    let units = env.path(".config/systemd/user");
    std::fs::remove_file(sysd.join("enabled-nier-health.timer")).unwrap();
    std::fs::remove_file(units.join("nier-tmux.service")).unwrap();
    std::os::unix::fs::symlink("/dev/null", units.join("nier-tmux.service")).unwrap();
    std::fs::write(sysd.join("masked-nier.service"), "").unwrap();
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
    assert_eq!(link_target(&units.join("nier-tmux.service")), "/dev/null");
    assert!(o.out.contains("note: nier-health.timer is not enabled: left as is") && o.out.contains("note: nier-tmux.service is masked: left as is") && o.out.contains("note: nier.service is masked: left as is"), "{}", o.out);
}

#[test]
fn uc_install_16_a_service_that_was_stopped_is_not_started_and_the_health_check_is_skipped() {
    let Some(env) = Env::new("c7c7c7c7c7c7") else { return };
    let tar = env.tarball("c7c7c7c7c7c7");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    std::fs::remove_file(env.root.path().join("sysd/active-nier.service")).unwrap();
    env.fake("curl", "exit 7");
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("note: nier.service was not running before this run and was not started: health check skipped"), "{}", o.out);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
}

#[test]
fn uc_install_6_a_missing_vital_prerequisite_stops_with_the_fix_and_writes_nothing() {
    let Some(env) = Env::new("b6b6b6b6b6b6") else { return };
    let tar = env.tarball("b6b6b6b6b6b6");
    let tar = tar.to_str().unwrap();
    let before = fingerprint(&env.home);

    let private = env.without_system_dirs_in_unit_path();
    std::fs::rename(env.path(".local/bin/claude"), env.root.path().join("claude-moved")).unwrap();
    let o = env.run_script(&private, &install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("claude not found in the PATH of the Nier unit") && o.err.contains("install Claude Code"), "{}", o.err);

    std::fs::copy(env.root.path().join("claude-moved"), env.fakebin.join("claude")).unwrap();
    let o = env.run_script(&private, &install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("outside the PATH of the Nier unit") && o.err.contains("fakebin/claude"), "{}", o.err);
    std::fs::remove_file(env.fakebin.join("claude")).unwrap();
    std::fs::copy(env.root.path().join("claude-moved"), env.path(".local/bin/claude")).unwrap();
    std::fs::set_permissions(env.path(".local/bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();

    std::fs::remove_file(env.path(".claude.json")).unwrap();
    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("run claude once and sign in"), "{}", o.err);
    std::fs::write(env.path(".claude.json"), "{\n  \"projects\": {}\n}\n").unwrap();

    env.fake("getconf", "echo 'glibc 2.31'");
    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("glibc 2.39 or newer") && o.err.contains("2.31"), "{}", o.err);
    env.fake("getconf", "echo 'glibc 2.43'");

    env.fake("systemctl", "[ \"$2\" = show-environment ] && exit 1\nexit 0");
    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("no user systemd session"), "{}", o.err);

    let after = fingerprint(&env.home);
    assert_eq!(after.keys().filter(|k| !before.contains_key(*k)).cloned().collect::<Vec<_>>(), Vec::<String>::new());
    assert!(!env.path(".local/lib/nier").exists() && !env.path(".config").exists());
    assert!(env.leftovers().is_empty());
}

#[test]
fn uc_install_7_a_source_build_is_not_switched_without_the_flag() {
    let Some(env) = Env::new("b7b7b7b7b7b7") else { return };
    let tar = env.tarball("b7b7b7b7b7b7");
    let tar = tar.to_str().unwrap();
    let built = env.root.path().join("checkout/target/release/nier");
    script(&built, "exit 0");
    std::fs::create_dir_all(env.path(".local/bin")).unwrap();
    std::os::unix::fs::symlink(&built, env.path(".local/bin/nier")).unwrap();
    let before = fingerprint(&env.home);

    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("a source build") && o.err.contains("--switch-from-source") && o.err.contains("nothing changed"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());

    let mut args = install_args(tar);
    args.push("--switch-from-source");
    let o = env.run(&args, &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(link_target(&env.path(".local/bin/nier")), env.path(".local/lib/nier/current/nier").to_string_lossy());
    assert!(built.is_file());
}

#[test]
fn uc_install_8_a_wrong_sha256_stops_before_anything_is_written() {
    let Some(env) = Env::new("b8b8b8b8b8b8") else { return };
    let tar = env.tarball("b8b8b8b8b8b8");
    std::fs::write(format!("{}.sha256", tar.display()), format!("{}  nier-linux-x86_64.tar.gz\n", "0".repeat(64))).unwrap();
    let before = fingerprint(&env.home);
    let o = env.run(&install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("sha256 mismatch") && o.err.contains("nothing was written"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());
}

#[test]
fn uc_install_1_each_processor_downloads_its_own_archive() {
    for arch in ["x86_64", "aarch64"] {
        let build = "d1d1d1d1d1d1";
        let Some(env) = Env::new(build) else { return };
        let tar = env.tarball(build);
        let name = format!("nier-linux-{arch}.tar.gz");
        let feed = env.root.path().join("feed");
        std::fs::create_dir_all(&feed).unwrap();
        std::fs::copy(&tar, feed.join(&name)).unwrap();
        std::fs::copy(format!("{}.sha256", tar.display()), feed.join(format!("{name}.sha256"))).unwrap();
        env.fake("uname", &format!("case \"$1\" in -m) echo {arch} ;; *) echo Linux ;; esac"));
        env.fake(
            "curl",
            &format!(
                r#"d="$(dirname "$HOME")"
if [ "$2" = -o ]; then echo "${{4##*/}}" >> "$d/fetched.log"; cp "$d/feed/${{4##*/}}" "$3"; else echo '{{"ok":true,"build":"{build}"}}'; fi"#
            ),
        );
        let o = env.run(&["--yes"], &SCREEN);
        assert_eq!(o.code, Some(0), "{arch}: {}{}", o.out, o.err);
        assert!(o.out.contains(&format!("{arch}, glibc")), "{}", o.out);
        let fetched = std::fs::read_to_string(env.root.path().join("fetched.log")).unwrap();
        assert_eq!(fetched, format!("{name}\n{name}.sha256\n"));
    }
}

#[test]
fn uc_install_1_another_processor_is_refused_before_anything_is_written() {
    let Some(env) = Env::new("d2d2d2d2d2d2") else { return };
    env.fake("uname", "case \"$1\" in -m) echo armv7l ;; *) echo Linux ;; esac");
    let before = fingerprint(&env.home);
    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("x86_64 and aarch64 Linux only (found Linux armv7l)"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
}

#[test]
fn uc_install_9_a_running_claude_leaves_trust_for_later_and_the_next_run_adds_it() {
    let Some(env) = Env::new("b9b9b9b9b9b9") else { return };
    let tar = env.tarball("b9b9b9b9b9b9");
    let tar = tar.to_str().unwrap();
    std::fs::write(env.root.path().join("claude-running"), "").unwrap();

    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("TRUST refused") && o.out.contains("note: folders not trusted yet: quit every claude process, then run nier migrate trust"), "{}", o.out);
    assert_eq!(std::fs::read_to_string(env.path(".claude.json")).unwrap(), "{\n  \"projects\": {}\n}\n");
    assert!(env.path(".local/lib/nier/current/nier").is_file() && env.path(".config/systemd/user/nier.service").is_symlink());

    std::fs::remove_file(env.root.path().join("claude-running")).unwrap();
    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!o.out.contains("TRUST refused") && !o.out.contains("not trusted yet"), "{}", o.out);
    assert!(std::fs::read_to_string(env.path(".claude.json")).unwrap().matches("hasTrustDialogAccepted\": true").count() == 3);

    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("installed: release b9b9b9b9b9b9") && o.out.contains("unit nier.service: linked") && o.out.contains("mcp nier: registered") && o.out.contains("icons 5/5"), "{}", o.out);
    assert!(o.out.contains("trust ~/.local/share/nier/topics: yes") && o.out.contains("trust ~/.cache/nier/repos: yes") && o.out.contains("nier.env: NIER_UPDATE_URL"), "{}", o.out);
}

#[test]
fn uc_install_9_a_trusted_parent_covers_the_folders_and_trust_is_not_run() {
    let Some(env) = Env::new("b8b8b8b8b8b8") else { return };
    let tar = env.tarball("b8b8b8b8b8b8");
    let tar = tar.to_str().unwrap();
    let home = env.home.display();
    let text = format!("{{\n  \"projects\": {{\n    \"{home}\": {{\n      \"hasTrustDialogAccepted\": true\n    }}\n  }}\n}}\n");
    std::fs::write(env.path(".claude.json"), &text).unwrap();

    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(env.calls().iter().all(|l| !l.starts_with("nier migrate trust")), "{:?}", env.calls());
    assert_eq!(std::fs::read_to_string(env.path(".claude.json")).unwrap(), text);

    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("trust ~/.local/share/nier/topics: yes") && o.out.contains("trust ~/.cache/nier/repos: yes"), "{}", o.out);
}

#[test]
fn uc_install_9_a_relative_or_tilde_folder_in_nier_env_does_not_hang_the_trust_check() {
    let Some(env) = Env::new("b7b7b7b7b7b7") else { return };
    let tar = env.tarball("b7b7b7b7b7b7");
    let tar = tar.to_str().unwrap();
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    std::fs::write(env.path(".config/nier/nier.env"), "NIER_TOPICS=~/topics\nNIER_REPOS=repos\n").unwrap();

    let o = env.run(&install_args(tar), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
}

#[test]
fn uc_install_17_status_compares_with_the_channel_this_machine_follows() {
    let Some(env) = Env::new("c1c1c1c1c1c1") else { return };
    let tar = env.tarball("c1c1c1c1c1c1");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&install_args(tar), &SCREEN).code, Some(0));
    let nier = env.path(".local/lib/nier/releases/c1c1c1c1c1c1/nier");
    script(
        &nier,
        r#"case "$NIER_UPDATE_URL" in
  */releases/latest/download) echo '{"current":"c1c1c1c1c1c1","latest":"d2d2d2d2d2d2","available":true}' ;;
  */releases/download/latest) echo '{"current":"c1c1c1c1c1c1","latest":"c1c1c1c1c1c1","available":false}' ;;
esac"#,
    );
    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("installed: release c1c1c1c1c1c1 (latest: c1c1c1c1c1c1)"), "{}", o.out);
    let envfile = env.path(".config/nier/nier.env");
    let text = std::fs::read_to_string(&envfile).unwrap().replace("releases/download/latest", "releases/latest/download");
    std::fs::write(&envfile, text).unwrap();
    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("installed: release c1c1c1c1c1c1 (stable: d2d2d2d2d2d2)"), "{}", o.out);
}

fn env_line(envfile: &Path, key: &str) -> Option<String> {
    std::fs::read_to_string(envfile).unwrap().lines().find_map(|l| l.strip_prefix(&format!("{key}=")).map(String::from))
}

#[test]
fn uc_install_18_a_usage_source_is_turned_on_only_with_its_address_and_key() {
    let cases: [(&str, &[(&str, &str)], &[(&str, &str)], &str); 2] = [
        ("meter", &[("NIER_USAGE", "meter")], &[("NIER_METER_URL", "https://usage.test")], "NIER_METER_URL"),
        ("ccflare", &[("NIER_CCFLARE_URL", "https://usage.test")], &[("NIER_CCFLARE_KEY_COMMAND", "keytool print key")], "NIER_CCFLARE_KEY_COMMAND or NIER_CCFLARE_KEY_FILE"),
    ];
    for (kind, first, second, missing) in cases {
        let Some(env) = Env::new("d1d1d1d1d1d1") else { return };
        let tar = env.tarball("d1d1d1d1d1d1");
        let envfile = env.path(".config/nier/nier.env");
        let o = env.run(&install_args(tar.to_str().unwrap()), first);
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        assert_eq!(env_line(&envfile, "NIER_USAGE").unwrap_or_default(), "");
        assert!(o.out.contains(&format!("note: no {missing}: no usage meter")), "{}", o.out);

        let o = env.run(&["--yes"], second);
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        assert_eq!(env_line(&envfile, "NIER_USAGE").as_deref(), Some(kind));
        assert_eq!(env_line(&envfile, second[0].0).as_deref(), Some(second[0].1));
        assert!(!o.out.contains(": no usage meter"), "{}", o.out);

        let before = fingerprint(&env.home);
        assert_eq!(env.run(&["--yes"], &[]).code, Some(0));
        assert_eq!(fingerprint(&env.home), before);
    }
}

#[test]
fn uc_install_18_two_keys_for_ccflare_are_refused_before_anything_is_written() {
    let Some(env) = Env::new("d2d2d2d2d2d2") else { return };
    let tar = env.tarball("d2d2d2d2d2d2");
    let before = fingerprint(&env.home);
    let o = env.run(&install_args(tar.to_str().unwrap()), &[("NIER_CCFLARE_URL", "https://usage.test"), ("NIER_CCFLARE_KEY_COMMAND", "keytool print key"), ("NIER_CCFLARE_KEY_FILE", "/k")]);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("only one of NIER_CCFLARE_KEY_COMMAND and NIER_CCFLARE_KEY_FILE"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
}

#[test]
fn uc_install_18_a_nier_env_that_names_the_service_without_its_address_is_repaired() {
    let Some(env) = Env::new("d3d3d3d3d3d3") else { return };
    let tar = env.tarball("d3d3d3d3d3d3");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "# kept\nNIER_USAGE=meter\nNIER_PERMISSION_JUDGE=nier\n").unwrap();
    let o = env.run(&["--yes", "--tarball", tar.to_str().unwrap()], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(std::fs::read_to_string(&envfile).unwrap().starts_with("# kept\nNIER_USAGE=\nNIER_PERMISSION_JUDGE=nier\n"));
    assert!(o.out.contains("note: changed NIER_USAGE"), "{}", o.out);
}

#[test]
fn an_empty_update_url_is_kept() {
    let Some(env) = Env::new("e1e1e1e1e1e1") else { return };
    let tar = env.tarball("e1e1e1e1e1e1");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "NIER_UPDATE_URL=\n").unwrap();

    let o = env.run(&install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some(""));
    assert!(o.out.contains("updates: off (from nier.env)"), "{}", o.out);

    let before = fingerprint(&env.home);
    let o = env.run(&["--yes"], &[("NIER_UPDATE_URL", "https://other.test/x"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("installed: release e1e1e1e1e1e1") && o.out.contains("updates: off (from nier.env)"), "{}", o.out);

    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("installed: release e1e1e1e1e1e1 (off: unknown)"), "{}", o.out);
    assert!(!env.stdin_log().iter().any(|l| l.starts_with("nier update")), "{:?}", env.stdin_log());
}

#[test]
fn an_empty_update_url_needs_a_tarball() {
    let Some(env) = Env::new("e2e2e2e2e2e2") else { return };
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    std::fs::write(env.path(".config/nier/nier.env"), "NIER_UPDATE_URL=\n").unwrap();
    let before = fingerprint(&env.home);

    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("updates are off in nier.env: give --tarball or --channel"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());
}

#[test]
fn channel_turns_updates_back_on() {
    let Some(env) = Env::new("e3e3e3e3e3e3") else { return };
    let tar = env.tarball("e3e3e3e3e3e3");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "NIER_UPDATE_URL=\n").unwrap();
    assert_eq!(env.run(&install_args(tar.to_str().unwrap()), &SCREEN).code, Some(0));
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some(""));

    let o = env.run(&["--yes", "--channel", "stable"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some("https://github.com/rom618/nier/releases/latest/download"));
    assert!(o.out.contains("updates: stable (from --channel)"), "{}", o.out);
}

/// A copy of bash that stays up until its stdin closes, so /proc/<pid>/exe is the path given.
fn program(at: &Path) -> Child {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(at);
    assert!(Command::new("cp").arg("/usr/bin/bash").arg(at).status().unwrap().success());
    Command::new(at).args(["-c", "read line"]).stdin(Stdio::piped()).spawn().unwrap()
}

fn running(child: &mut Child) -> bool {
    child.try_wait().unwrap().is_none()
}

fn end(mut child: Child) {
    drop(child.stdin.take());
    child.wait().unwrap();
}

/// Every file and link of the home, without the caches the desktop tools keep.
fn entries(env: &Env) -> Vec<String> {
    fingerprint(&env.home)
        .into_iter()
        .filter(|(k, v)| !v.starts_with("dir ") && !k.ends_with("icon-theme.cache") && !k.ends_with("mimeinfo.cache"))
        .map(|(k, _)| k)
        .collect()
}

fn install(env: &Env, build: &str) {
    let tar = env.tarball(build);
    let o = env.run(&install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
}

fn mcp_removed(calls: &[String]) -> bool {
    calls.iter().any(|l| l.starts_with("claude mcp remove"))
}

#[test]
fn uc_install_24_uninstall_removes_what_install_added_and_keeps_nier_env_and_the_data() {
    let Some(env) = Env::new("f1f1f1f1f1f1") else { return };
    let mut expected = entries(&env);
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    std::fs::write(env.path(".config/nier/mirror.json"), "{}").unwrap();
    install(&env, "f1f1f1f1f1f1");
    let lib = env.path(".local/lib/nier");
    std::fs::copy(repo().join("install.sh"), lib.join("current/install.sh")).unwrap();
    std::fs::write(lib.join("update-state.json"), r#"{"state":"done","build":"f1f1f1f1f1f1","step":"done","at":1}"#).unwrap();
    for data in [".local/share/nier/nier.db", ".local/state/nier/client-token"] {
        std::fs::create_dir_all(env.path(data).parent().unwrap()).unwrap();
        std::fs::write(env.path(data), "mine").unwrap();
    }
    assert!(env.path(".config/systemd/user/nier-mirror-push.timer").is_symlink());
    let envfile = std::fs::read(env.path(".config/nier/nier.env")).unwrap();
    let applied = env.mutating_systemctl().len();

    let o = env.run_script(&lib.join("current/install.sh"), &["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("kept: ~/.config/nier/nier.env") && o.out.contains("~/.local/share/nier") && o.out.trim_end().ends_with("done"), "{}", o.out);
    assert_eq!(
        env.mutating_systemctl().split_off(applied),
        vec![
            "--user stop nier-health.timer nier.service nier-tmux.service nier-mirror-push.timer",
            "--user disable nier-health.timer nier.service nier-tmux.service nier-mirror-push.timer",
            "--user daemon-reload",
        ]
    );
    assert!(env.calls().contains(&"claude mcp remove nier -s user".to_string()), "{:?}", env.calls());
    assert!(!lib.exists());
    for kept in [".config/nier/mirror.json", ".config/nier/nier.env", ".local/share/nier/nier.db", ".local/state/nier/client-token"] {
        expected.push(kept.to_string());
    }
    expected.sort();
    assert_eq!(entries(&env), expected);
    assert_eq!(std::fs::read(env.path(".config/nier/nier.env")).unwrap(), envfile);

    let before = fingerprint(&env.home);
    let applied = env.mutating_systemctl().len();
    let calls = env.calls().len();
    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
    assert!(!mcp_removed(&env.calls().split_off(calls)));
}

#[test]
fn uc_install_30_uninstall_removes_the_programs_and_caches_and_names_everything_it_leaves() {
    let Some(env) = Env::new("f7f7f7f7f7f7") else { return };
    install(&env, "f7f7f7f7f7f7");
    let kept = [".cache/nier/bin/mine", ".cache/nier/topics/1/out/a.md", ".claude.json.before-nier-42"];
    let window = [".local/share/app.nier.client", ".cache/app.nier.client", ".config/app.nier.client"];
    let window_files = window.map(|folder| format!("{folder}/state"));
    for file in kept.iter().copied().chain([".cache/nier/bin/nier", ".cache/nier/bin/nier.tmp-7"]).chain(window_files.iter().map(String::as_str)) {
        std::fs::create_dir_all(env.path(file).parent().unwrap()).unwrap();
        std::fs::write(env.path(file), "x").unwrap();
    }
    let before = fingerprint(&env.home);

    let dry = env.run(&["uninstall", "--dry-run"], &[]);
    assert_eq!(dry.code, Some(0), "{}{}", dry.out, dry.err);
    assert!(dry.out.contains("would: remove ~/.cache/nier/bin/nier"), "{}", dry.out);
    for folder in window {
        assert!(dry.out.contains(&format!("would: remove ~/{folder} ")) && !dry.out.contains(&format!("left: ~/{folder} ")), "{folder}: {}", dry.out);
    }
    assert_eq!(fingerprint(&env.home), before);

    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!env.path(".cache/nier/bin/nier").exists() && !env.path(".cache/nier/bin/nier.tmp-7").exists(), "{}", o.out);
    for file in kept {
        assert!(env.path(file).is_file(), "{file}: {}", o.out);
    }
    for folder in window {
        assert!(!env.path(folder).exists(), "{folder}: {}", o.out);
    }
    for left in ["left: ~/.cache/nier ", "left: ~/.claude.json.before-nier-42 "] {
        assert!(o.out.contains(left), "{left}: {}", o.out);
    }
    for kept in ["kept: ~/.config/nier/nier.env", "~/.local/share/nier", "~/.local/state/nier", "conversations in ~/.claude"] {
        assert!(o.out.contains(kept), "{kept}: {}", o.out);
    }
}

#[test]
fn uc_install_30_a_cache_that_holds_no_file_goes_whole() {
    let Some(env) = Env::new("f8f8f8f8f8f8") else { return };
    install(&env, "f8f8f8f8f8f8");
    std::fs::create_dir_all(env.path(".cache/nier/bin")).unwrap();
    std::fs::write(env.path(".cache/nier/bin/nier"), "x").unwrap();
    std::fs::create_dir_all(env.path(".cache/nier/topics/1/work")).unwrap();
    let dry = env.run(&["uninstall", "--dry-run"], &[]);
    assert!(dry.out.contains("would: remove ~/.cache/nier (empty folders)") && !dry.out.contains("left: ~/.cache/nier "), "{}", dry.out);
    assert!(env.path(".cache/nier/topics/1/work").is_dir());
    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!env.path(".cache/nier").exists() && !o.out.contains("left: ~/.cache/nier "), "{}", o.out);
}

#[test]
fn uc_install_25_uninstall_ends_the_programs_of_the_release_folder_and_a_dry_run_only_says_so() {
    let Some(env) = Env::new("f2f2f2f2f2f2") else { return };
    install(&env, "f2f2f2f2f2f2");
    let lib = env.path(".local/lib/nier");
    let mut window = program(&lib.join("nier-client"));
    let mut neighbour = program(&env.path(".local/lib/nier-other/nier"));
    let before = fingerprint(&env.home);
    let applied = env.mutating_systemctl().len();
    let calls = env.calls().len();

    let o = env.run(&["uninstall", "--dry-run"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
    assert!(!mcp_removed(&env.calls().split_off(calls)));
    for would in ["would: run systemctl --user stop ", "would: end the programs running from ~/.local/lib/nier", "would: remove ~/.local/lib/nier", "would: run claude mcp remove nier -s user"] {
        assert!(o.out.contains(would), "{would}: {}", o.out);
    }
    assert!(o.out.trim_end().ends_with("dry run, nothing changed"), "{}", o.out);
    assert!(running(&mut window) && running(&mut neighbour));

    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!running(&mut window), "{}", o.out);
    assert!(running(&mut neighbour), "{}", o.out);
    assert!(!lib.exists() && env.path(".local/lib/nier-other/nier").is_file());
    end(window);
    end(neighbour);
}

#[test]
fn uc_install_26_uninstall_leaves_what_is_not_the_installers() {
    let Some(env) = Env::new("f3f3f3f3f3f3") else { return };
    install(&env, "f3f3f3f3f3f3");
    let checkout = env.root.path().join("checkout");
    script(&checkout.join("nier"), "exit 0");
    std::fs::write(checkout.join("nier.service"), "[Service]\n").unwrap();
    let launcher = env.path(".local/share/applications/nier-client.desktop");
    let icon = env.path(".local/share/icons/hicolor/32x32/apps/nier.png");
    let units = env.path(".config/systemd/user");
    std::fs::write(&launcher, "[Desktop Entry]\nName=Mine\n").unwrap();
    std::fs::remove_file(&icon).unwrap();
    std::fs::write(&icon, "my icon").unwrap();
    for name in ["nier", "nier-client"] {
        std::fs::remove_file(env.path(".local/bin").join(name)).unwrap();
        std::os::unix::fs::symlink(checkout.join("nier"), env.path(".local/bin").join(name)).unwrap();
    }
    std::fs::remove_file(units.join("nier.service")).unwrap();
    std::os::unix::fs::symlink(checkout.join("nier.service"), units.join("nier.service")).unwrap();
    std::fs::remove_file(units.join("nier-tmux.service")).unwrap();
    std::fs::write(units.join("nier-tmux.service"), "[Service]\n# mine\n").unwrap();
    std::fs::remove_file(units.join("nier-health.timer")).unwrap();
    std::os::unix::fs::symlink("/dev/null", units.join("nier-health.timer")).unwrap();
    script(
        &env.path(".local/bin/claude"),
        r#"d="$(dirname "$HOME")"
echo "claude $*" >> "$d/calls.log"
if [ "$1 $2" = "mcp get" ]; then printf 'nier:\n  Scope: User config\n  Command: /opt/other/nier\n'; fi
exit 0"#,
    );
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!env.path(".local/lib/nier").exists());
    assert_eq!(std::fs::read_to_string(&launcher).unwrap(), "[Desktop Entry]\nName=Mine\n");
    assert_eq!(std::fs::read_to_string(&icon).unwrap(), "my icon");
    assert_eq!(link_target(&env.path(".local/bin/nier")), checkout.join("nier").to_string_lossy());
    assert_eq!(link_target(&env.path(".local/bin/nier-client")), checkout.join("nier").to_string_lossy());
    assert_eq!(link_target(&units.join("nier.service")), checkout.join("nier.service").to_string_lossy());
    assert_eq!(std::fs::read_to_string(units.join("nier-tmux.service")).unwrap(), "[Service]\n# mine\n");
    assert_eq!(link_target(&units.join("nier-health.timer")), "/dev/null");
    assert!(!units.join("nier-health.service").is_symlink() && !units.join("nier-update.service").is_symlink());
    assert_eq!(env.mutating_systemctl().split_off(applied), vec!["--user daemon-reload"]);
    assert!(!mcp_removed(&env.calls()));
    for note in [
        "is not the launcher Nier installed: left as is",
        "nier.service does not lead into ~/.local/lib/nier: left as is",
        "nier-tmux.service does not lead into ~/.local/lib/nier: left as is",
        "MCP server nier uses another command (/opt/other/nier): left as is",
    ] {
        assert!(o.out.contains(note), "{note}: {}", o.out);
    }
}

#[test]
fn uc_install_27_uninstall_leaves_a_source_build_alone() {
    let Some(env) = Env::new("f4f4f4f4f4f4") else { return };
    let built = env.root.path().join("checkout/nier");
    script(&built, "exit 0");
    std::os::unix::fs::symlink(&built, env.path(".local/bin/nier")).unwrap();
    std::fs::create_dir_all(env.path(".config/systemd/user")).unwrap();
    std::fs::write(env.path(".config/systemd/user/nier.service"), "[Service]\n").unwrap();
    std::fs::write(env.root.path().join("mcp-registered"), "").unwrap();
    let before = fingerprint(&env.home);

    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty(), "{:?}", env.mutating_systemctl());
    assert!(!mcp_removed(&env.calls()), "{:?}", env.calls());
    assert!(o.out.contains("note: MCP server nier runs ~/.local/bin/nier, which is not this release: left as is"), "{}", o.out);
}

#[test]
fn uc_install_28_uninstall_refuses_while_an_update_is_running() {
    let Some(env) = Env::new("f5f5f5f5f5f5") else { return };
    install(&env, "f5f5f5f5f5f5");
    let state = env.path(".local/lib/nier/update-state.json");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let write = |at: u64| std::fs::write(&state, format!(r#"{{"state":"running","build":"b","step":"download","at":{at}}}"#)).unwrap();
    write(now - 60);
    let before = fingerprint(&env.home);
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("an update is running"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());

    write(now - 901);
    let o = env.run(&["uninstall"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!env.path(".local/lib/nier").exists());
}

/// Every folder given here stays inside the temporary directory: a broken guard must not reach the machine.
#[test]
fn uc_install_29_uninstall_refuses_a_folder_that_is_not_a_release_install() {
    let Some(env) = Env::new("f6f6f6f6f6f6") else { return };
    install(&env, "f6f6f6f6f6f6");
    for dir in [env.home.clone(), env.root.path().to_path_buf()] {
        std::fs::create_dir_all(dir.join("releases/x")).unwrap();
        std::fs::write(dir.join("releases/x/BUILD"), "x\n").unwrap();
    }
    std::fs::create_dir_all(env.path("documents")).unwrap();
    std::fs::write(env.path("documents/mine"), "x").unwrap();
    let before = fingerprint(&env.home);
    let applied = env.mutating_systemctl().len();
    let home = env.home.to_str().unwrap().to_string();
    let above = env.root.path().to_str().unwrap().to_string();
    let other = env.path("documents").to_str().unwrap().to_string();

    for (dir, why) in [(home.as_str(), "holds your home folder"), (above.as_str(), "holds your home folder"), ("lib", "must be an absolute path"), (other.as_str(), "holds no Nier release")] {
        let o = env.run(&["uninstall"], &[("NIER_UPDATE_DIR", dir)]);
        assert_eq!(o.code, Some(1), "{dir}: {}{}", o.out, o.err);
        assert!(o.err.contains(why), "{dir}: {}", o.err);
        assert_eq!(fingerprint(&env.home), before, "{dir}");
        assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new(), "{dir}");
    }
}

const OWN_URL: &str = "https://feed.test/own";
const OWN_REFUSAL: &str = "this build has its own update address";

fn logging_curl(env: &Env, build: &str) {
    env.fake("curl", &format!("echo \"curl $*\" >> \"$(dirname \"$HOME\")/calls.log\"\ncase \"$*\" in *' -o '*) exit 7 ;; esac\necho '{{\"ok\":true,\"build\":\"{build}\"}}'"));
}

fn downloads(env: &Env) -> Vec<String> {
    env.calls().into_iter().filter(|l| l.starts_with("curl ") && l.contains(" -o ")).collect()
}

#[test]
fn uc_install_31_a_build_with_updates_off_writes_an_empty_line_and_downloads_nothing() {
    let Some(env) = Env::new("d1d1d1d1d1d1") else { return };
    let (tar, own) = env.own_build("d1d1d1d1d1d1", "off");
    logging_curl(&env, "d1d1d1d1d1d1");
    let before = fingerprint(&env.home);
    let o = env.run_script(&own, &["--yes"], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("this build has updates off: give --tarball"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);

    let o = env.run_script(&own, &install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("updates: off (from this build)"), "{}", o.out);
    assert_eq!(std::fs::read_to_string(env.path(".config/nier/nier.env")).unwrap(), "NIER_UPDATE_URL=\n");
    assert!(downloads(&env).is_empty(), "{:?}", downloads(&env));
}

#[test]
fn uc_install_31_a_build_with_its_own_address_downloads_from_it_and_writes_it() {
    let Some(env) = Env::new("d2d2d2d2d2d2") else { return };
    let (tar, own) = env.own_build("d2d2d2d2d2d2", &format!("{OWN_URL}/"));
    logging_curl(&env, "d2d2d2d2d2d2");
    let o = env.run_script(&own, &["--yes"], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains(&format!("could not download {OWN_URL}/nier-linux-x86_64.tar.gz")), "{}", o.err);

    let o = env.run_script(&own, &install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("updates: custom (from this build)"), "{}", o.out);
    assert_eq!(std::fs::read_to_string(env.path(".config/nier/nier.env")).unwrap(), format!("NIER_UPDATE_URL={OWN_URL}\n"));
    assert!(downloads(&env).iter().all(|l| !l.contains("github.com")), "{:?}", downloads(&env));
}

#[test]
fn uc_install_32_a_build_with_its_own_updates_refuses_a_channel_and_writes_nothing() {
    let Some(env) = Env::new("d3d3d3d3d3d3") else { return };
    let (tar, own) = env.own_build("d3d3d3d3d3d3", "off");
    let tar = tar.to_str().unwrap();
    let before = fingerprint(&env.home);
    let o = env.run_script(&own, &["--yes", "--channel", "stable", "--tarball", tar], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains(OWN_REFUSAL), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.calls().iter().all(|l| !l.starts_with("claude mcp add") && !l.starts_with("nier ")), "{:?}", env.calls());

    assert_eq!(env.run_script(&own, &install_args(tar), &SCREEN).code, Some(0));
    let before = fingerprint(&env.home);
    let o = env.run(&["--yes", "--channel", "latest"], &SCREEN);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains(OWN_REFUSAL), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
}

#[test]
fn uc_install_33_the_public_script_keeps_an_installed_builds_own_updates_and_a_line_of_nier_env() {
    let Some(env) = Env::new("d4d4d4d4d4d4") else { return };
    let (tar, own) = env.own_build("d4d4d4d4d4d4", OWN_URL);
    let envfile = env.path(".config/nier/nier.env");
    std::fs::create_dir_all(envfile.parent().unwrap()).unwrap();
    std::fs::write(&envfile, "NIER_UPDATE_URL=https://mine.test/x\n").unwrap();

    let o = env.run_script(&own, &install_args(tar.to_str().unwrap()), &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), "NIER_UPDATE_URL=https://mine.test/x\n");

    std::fs::write(&envfile, "").unwrap();
    let o = env.run(&["--yes"], &SCREEN);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("updates: custom (from this build)"), "{}", o.out);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), format!("NIER_UPDATE_URL={OWN_URL}\n"));
}
