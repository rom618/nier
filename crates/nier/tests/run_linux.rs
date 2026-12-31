#![cfg(target_os = "linux")]

use nier::services::run_records::{self, Record};
use rustix::process::{Pid, Signal, kill_process};
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const NIER: &str = env!("CARGO_BIN_EXE_nier");
const TOKEN: &str = "made-up-token";
const MIB: u64 = 1 << 20;

/// A private records folder with the switch on.
struct Bench {
    dir: tempfile::TempDir,
}

impl Bench {
    fn new() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("on"), "").unwrap();
        std::fs::write(dir.path().join("key"), "made-up-key").unwrap();
        Bench { dir }
    }

    fn with_env<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        command.env("NIER_RUN_DIR", self.dir.path()).env("NIER_WORKER_TOKEN", TOKEN).env_remove("NIER_RUN_PARENT")
    }

    fn command<S: AsRef<OsStr>>(&self, argv: &[S]) -> Command {
        let mut command = Command::new(NIER);
        self.with_env(&mut command).args(["run", "--"]).args(argv);
        command
    }

    fn sh(&self, script: &str) -> Command {
        self.command(&["sh", "-c", script])
    }

    fn files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.dir.path()).unwrap().map(|e| e.unwrap().path()).filter(|p| !["on", "key"].contains(&p.file_name().unwrap().to_str().unwrap())).collect()
    }

    fn record(&self) -> Record {
        let files = self.files();
        assert_eq!(files.len(), 1, "{files:?}");
        run_records::read(&files[0]).unwrap()
    }
}

fn has_user_systemd() -> bool {
    let answers = Command::new("busctl")
        .args(["--user", "--quiet", "--timeout=2", "call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.DBus.Peer", "Ping"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let found = answers && Path::new("/sys/fs/cgroup/cgroup.controllers").exists();
    if !found {
        eprintln!("skipped: no user systemd");
    }
    found
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn output(mut command: Command) -> Output {
    command.output().unwrap()
}

/// Starts it and returns once its first line has arrived.
fn started(mut command: Command) -> (Child, std::process::ChildStdout) {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut byte = [0u8];
    while byte != *b"\n" {
        out.read_exact(&mut byte).unwrap();
    }
    (child, out)
}

fn send(child: &Child, signal: Signal) {
    kill_process(Pid::from_child(child), signal).unwrap();
}

#[test]
fn the_exit_code_is_the_command_s() {
    for code in [0, 3] {
        let bench = Bench::new();
        let out = output(bench.sh(&format!("exit {code}")));
        assert_eq!(out.status.code(), Some(code), "{}", text(&out.stderr));
        assert_eq!(bench.record().end.unwrap().code, code);
    }
}

#[test]
fn a_command_killed_by_a_signal_ends_nier_run_the_same_way() {
    for (name, signal) in [("INT", 2), ("TERM", 15), ("KILL", 9), ("PIPE", 13)] {
        let bench = Bench::new();
        let status = output(bench.sh(&format!("kill -{name} $$"))).status;
        assert_eq!((status.signal(), status.code()), (Some(signal), None), "{name}");
        assert_eq!(bench.record().end.unwrap().code, 128 + signal, "{name}");
    }
}

#[test]
fn a_program_that_cannot_start_says_so_in_one_line() {
    let folder = tempfile::tempdir().unwrap();
    let plain = folder.path().join("plain");
    std::fs::write(&plain, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    for (program, code) in [("nier-no-such-program", 127), (plain.to_str().unwrap(), 126)] {
        for held in [true, false] {
            let bench = Bench::new();
            let mut command = bench.command(&[program]);
            if !held {
                command.env_remove("NIER_RUN_DIR");
            }
            let out = output(command);
            let said = text(&out.stderr);
            assert_eq!(out.status.code(), Some(code), "{said}");
            assert_eq!(said.lines().count(), 1, "{said}");
            assert!(said.starts_with(&format!("nier run: cannot start {program}: ")), "{said}");
            assert!(out.stdout.is_empty());
            if held {
                assert_eq!(bench.record().end.unwrap().code, code);
            }
        }
    }
}

#[test]
fn a_script_without_a_first_line_runs_as_it_does_from_a_shell() {
    let folder = tempfile::tempdir().unwrap();
    // Written by another process: a program this one still holds open for writing would not start.
    let made = Command::new("sh").args(["-c", r#"echo 'echo "$NIER_RUN_PARENT $1"; exit 7' > "$0/nier-plain" && chmod 755 "$0/nier-plain""#]).arg(folder.path()).status().unwrap();
    assert!(made.success());
    let path = format!("{}:{}", folder.path().display(), std::env::var("PATH").unwrap());
    for program in [folder.path().join("nier-plain").into_os_string(), "nier-plain".into()] {
        let bench = Bench::new();
        let mut command = bench.command(&[program.as_os_str(), OsStr::new("two words")]);
        command.env("PATH", &path);
        let out = output(command);
        let record = bench.record();
        assert_eq!(out.status.code(), Some(7), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), format!("{}-{} two words\n", record.pid, record.start));
    }
}

#[test]
fn bad_arguments_give_the_usage_and_2() {
    for args in [&["run"][..], &["run", "--"], &["run", "true"]] {
        let out = Command::new(NIER).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(text(&out.stderr), "usage: nier run -- PROGRAM [ARGUMENT...]\n");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn output_arrives_while_the_command_runs() {
    let bench = Bench::new();
    let start = Instant::now();
    let mut child = bench.sh("printf a; sleep 1; printf b").stdout(Stdio::piped()).spawn().unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut first = [0u8];
    out.read_exact(&mut first).unwrap();
    assert!(start.elapsed() < Duration::from_millis(800), "{:?}", start.elapsed());
    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    assert_eq!((first, rest.as_str()), (*b"a", "b"));
    assert!(child.wait().unwrap().success());
}

#[test]
fn input_and_both_outputs_pass_untouched() {
    let bench = Bench::new();
    let mut input = vec![0u8; MIB as usize];
    getrandom::fill(&mut input).unwrap();
    let mut child = bench.sh("cat; echo aside >&2").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let sent = input.clone();
    let writer = std::thread::spawn(move || stdin.write_all(&sent).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.stdout == input, "{} bytes back", out.stdout.len());
    assert_eq!(text(&out.stderr), "aside\n");
}

#[test]
fn nier_s_own_log_setting_adds_nothing() {
    let bench = Bench::new();
    let mut command = bench.sh("echo only");
    command.env("RUST_LOG", "trace");
    let out = output(command);
    assert_eq!((text(&out.stdout).as_str(), text(&out.stderr).as_str()), ("only\n", ""));
}

#[test]
fn a_descriptor_opened_by_the_caller_reaches_the_command() {
    let bench = Bench::new();
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "from three").unwrap();
    let mut command = Command::new("sh");
    bench.with_env(&mut command).args(["-c", r#"exec "$0" run -- sh -c 'cat <&3' 3<"$1""#, NIER]).arg(file.path());
    assert_eq!(text(&output(command).stdout), "from three");
    assert!(bench.record().end.is_some());
}

#[test]
fn the_folder_and_the_arguments_are_the_caller_s() {
    let bench = Bench::new();
    let folder = tempfile::tempdir().unwrap();
    let raw = OsStr::from_bytes(b"two  words\xff");
    let mut command = bench.command(&[OsStr::new("sh"), OsStr::new("-c"), OsStr::new(r#"pwd -P; printf %s "$1""#), OsStr::new("sh"), raw]);
    command.current_dir(folder.path());
    let out = output(command);
    let mut wanted = std::fs::canonicalize(folder.path()).unwrap().into_os_string().into_encoded_bytes();
    wanted.push(b'\n');
    wanted.extend_from_slice(raw.as_bytes());
    assert_eq!(out.stdout, wanted);
}

#[test]
fn the_record_names_the_command_without_the_token_or_the_folder() {
    let bench = Bench::new();
    let folder = tempfile::tempdir().unwrap();
    let mut command = bench.command(&["sleep", "0"]);
    command.current_dir(folder.path());
    let child = command.spawn().unwrap();
    let pid = child.id();
    assert!(child.wait_with_output().unwrap().status.success());
    let record = bench.record();
    let end = record.end.clone().unwrap();
    assert_eq!((record.v, record.pid, record.program.as_str()), (1, pid, "sleep"));
    assert_eq!(record.words_hash, run_records::keyed(b"made-up-key", b"sleep 0"));
    assert_eq!(record.id, format!("{}-{pid}", record.queued));
    assert_eq!(record.worker, nier::services::workers::token_hash(TOKEN));
    let here = std::fs::canonicalize(folder.path()).unwrap();
    assert_eq!(record.folder, run_records::keyed(b"made-up-key", here.as_os_str().as_bytes()));
    assert!(record.start > 0 && record.queued <= record.started && record.started <= end.at);
    let raw = std::fs::read_to_string(&bench.files()[0]).unwrap();
    assert!(!raw.contains(TOKEN) && !raw.contains(folder.path().to_str().unwrap()), "{raw}");
    assert_eq!(std::fs::metadata(&bench.files()[0]).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn the_command_is_born_in_the_job_group_beside_its_caller() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let out = output(bench.sh("cat /proc/self/cgroup"));
    let path = text(&out.stdout).trim().to_string();
    let record = bench.record();
    assert!(path.ends_with(&format!("/nier-run-{}.scope/job", record.id)), "{path}");
    let own = std::fs::read_to_string("/proc/self/cgroup").unwrap();
    if let Some(slice) = own.split("user@").nth(1).and_then(|p| p.split('/').filter(|s| s.ends_with(".slice")).next_back()) {
        assert!(path.contains(&format!("/{slice}/nier-run-")), "{path} {own}");
    }
    let end = record.end.unwrap();
    assert_eq!((end.why, end.left), (None, 0));
    assert!(end.usage.cpu_ms.is_some() && end.usage.peak_full.is_some() && end.usage.read.is_some(), "{:?}", end.usage);
}

#[test]
fn processor_time_is_counted() {
    let bench = Bench::new();
    let out = output(bench.sh("ulimit -t 1; while :; do :; done"));
    assert!(!out.status.success());
    let usage = bench.record().end.unwrap().usage;
    assert!(usage.cpu_ms.unwrap() > 800, "{usage:?}");
}

#[test]
fn the_peak_of_memory_is_sampled() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    assert!(output(bench.sh(r#"x=$(head -c 200000000 /dev/zero | tr '\0' a); sleep 2.5"#)).status.success());
    let usage = bench.record().end.unwrap().usage;
    println!("200 MB held by a shell: {usage:?}");
    assert!(usage.peak.unwrap() > 150 * MIB, "{usage:?}");
}

#[test]
fn the_file_cache_is_outside_the_peak() {
    if !has_user_systemd() {
        return;
    }
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let cached = rustix::fs::statfs(folder.path()).unwrap().f_type != 0x0102_1994;
    let file = folder.path().join("large");
    let bench = Bench::new();
    let mut command = bench.sh(r#"head -c 314572800 /dev/zero > "$0"; cat "$0" > /dev/null; sleep 1"#);
    command.arg(&file);
    assert!(output(command).status.success());
    let usage = bench.record().end.unwrap().usage;
    println!("300 MiB file read: {usage:?}");
    if cached {
        assert!(usage.peak_full.unwrap().saturating_sub(usage.peak.unwrap()) > 100 * MIB, "{usage:?}");
    }
}

#[test]
fn a_process_left_behind_lives_on_and_is_counted() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let folder = tempfile::tempdir().unwrap();
    let mut command = bench.sh(r#"sleep 30 > "$0/out" 2>&1 & echo $! > "$0/pid""#);
    command.arg(folder.path());
    let start = Instant::now();
    assert!(output(command).status.success());
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    let pid: i32 = std::fs::read_to_string(folder.path().join("pid")).unwrap().trim().parse().unwrap();
    let alive = nier::platform::proc::start_time(pid as u32).is_some();
    let group = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
    kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL).unwrap();
    assert!(alive);
    assert_eq!(group, std::fs::read_to_string("/proc/self/cgroup").unwrap());
    assert_eq!(bench.record().end.unwrap().left, 1);
}

/// Ends the process if a test leaves it, stopped or not.
struct Ended(Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn line(out: &mut std::process::ChildStdout) -> String {
    let (mut said, mut byte) = (Vec::new(), [0u8]);
    while byte != *b"\n" {
        out.read_exact(&mut byte).unwrap();
        said.push(byte[0]);
    }
    text(&said).trim_end().to_string()
}

#[test]
fn each_signal_reaches_the_command_as_it_was_sent() {
    let bench = Bench::new();
    let traps = "for s in HUP INT QUIT USR1 USR2 ALRM WINCH; do trap \"echo $s\" $s; done; trap 'echo TERM; exit 3' TERM; echo ready; i=0; while [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done";
    let (child, mut out) = started(bench.sh(traps));
    let mut child = Ended(child);
    for (signal, name) in [(Signal::HUP, "HUP"), (Signal::INT, "INT"), (Signal::QUIT, "QUIT"), (Signal::USR1, "USR1"), (Signal::USR2, "USR2"), (Signal::ALARM, "ALRM"), (Signal::WINCH, "WINCH"), (Signal::TERM, "TERM")] {
        send(&child.0, signal);
        assert_eq!(line(&mut out), name);
    }
    assert_eq!(child.0.wait().unwrap().code(), Some(3));
}

#[test]
fn a_signal_the_command_ignores_changes_nothing() {
    let bench = Bench::new();
    let (mut child, mut out) = started(bench.sh("trap '' TERM HUP; echo ready; sleep 1; echo done"));
    send(&child, Signal::TERM);
    send(&child, Signal::HUP);
    assert_eq!(line(&mut out), "done");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn a_signal_to_nier_run_reaches_the_command_and_it_alone() {
    let bench = Bench::new();
    let (mut child, mut out) = started(bench.sh("sleep 30 >/dev/null & echo ready; echo $!; wait"));
    let left = Pid::from_raw(line(&mut out).parse().unwrap()).unwrap();
    send(&child, Signal::TERM);
    assert_eq!(child.wait().unwrap().signal(), Some(15));
    let lives = alive(left);
    let _ = kill_process(left, Signal::KILL);
    assert!(lives);
}

/// The state letter of `/proc`: `T` when stopped.
fn state_of(pid: u32) -> char {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(") ").and_then(|(_, rest)| rest.chars().next()).unwrap_or('?')
}

fn becomes(pid: u32, state: char) {
    let start = Instant::now();
    while state_of(pid) != state {
        assert!(start.elapsed() < Duration::from_secs(5), "{pid} is {}, not {state}", state_of(pid));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_command_that_stops_stops_nier_run_and_both_go_on() {
    for (script, sent) in [("echo ready; kill -STOP $$; echo resumed", None), ("echo ready; sleep 1; echo resumed", Some(Signal::TSTP))] {
        let bench = Bench::new();
        let mut command = bench.sh(script);
        // A group of its own: in an orphaned one, the system drops the stop of a terminal.
        command.process_group(0);
        let (child, mut out) = started(command);
        let mut child = Ended(child);
        if let Some(signal) = sent {
            send(&child.0, signal);
        }
        becomes(child.0.id(), 'T');
        send(&child.0, Signal::CONT);
        assert_eq!(line(&mut out), "resumed");
        assert_eq!(child.0.wait().unwrap().code(), Some(0));
    }
}

/// Runs a shell line on a terminal of its own with `$NIER` set, types `keys` once it has said `ready`, and
/// returns all it showed.
fn on_a_terminal(shell_line: &str, keys: &[u8]) -> String {
    let bench = Bench::new();
    let mut command = Command::new("script");
    bench.with_env(&mut command).args(["-qec", shell_line, "/dev/null"]).env("SHELL", "/bin/bash").env("NIER", NIER);
    let mut child = Ended(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    let mut out = child.0.stdout.take().unwrap();
    let mut shown = Vec::new();
    let mut byte = [0u8];
    while !text(&shown).contains("ready") {
        out.read_exact(&mut byte).unwrap();
        shown.push(byte[0]);
    }
    std::thread::sleep(Duration::from_millis(300));
    child.0.stdin.as_mut().unwrap().write_all(keys).unwrap();
    out.read_to_end(&mut shown).unwrap();
    child.0.wait().unwrap();
    text(&shown)
}

#[test]
fn an_interrupt_typed_at_a_terminal_stops_the_loop_that_runs_the_command() {
    let shown = on_a_terminal(r#"for i in 1 2 3; do "$NIER" run -- sh -c 'echo ready; exec sleep 1.5'; echo after-$i; done; echo end"#, b"\x03");
    assert!(!shown.contains("after-") && !shown.contains("end"), "{shown:?}");
}

#[test]
fn an_interrupt_typed_at_a_terminal_reaches_the_command_once() {
    let shown = on_a_terminal(r#""$NIER" run -- sh -c 'trap "echo caught" INT; echo ready; i=0; while [ $i -lt 10 ]; do sleep 0.1; i=$((i+1)); done; echo end'"#, b"\x03");
    assert_eq!((shown.matches("caught").count(), shown.contains("end")), (1, true), "{shown:?}");
}

#[test]
fn a_stop_typed_at_a_terminal_suspends_the_job_and_fg_resumes_it() {
    let shown = on_a_terminal(r#"set -m; "$NIER" run -- sh -c 'echo ready; sleep 1; echo slept'; echo stopped-$?; fg; echo end-$?"#, b"\x1a");
    let at = |what: &str| shown.find(what).unwrap_or_else(|| panic!("no {what}: {shown:?}"));
    assert!(at("stopped-148") < at("\nslept\r") && at("\nslept\r") < at("end-0"), "{shown:?}");
}

/// Starts `command` as the leader of a session on a terminal of its own: returns the side that closes it.
fn leading_a_terminal(mut command: Command) -> (File, Child) {
    let open = |path: &str| File::options().read(true).write(true).custom_flags(libc::O_NOCTTY).open(path).unwrap();
    let terminal = open("/dev/ptmx");
    let mut name = [0; 64];
    // SAFETY: the descriptor is open and the buffer has the length given.
    let named = unsafe { libc::unlockpt(terminal.as_raw_fd()) == 0 && libc::ptsname_r(terminal.as_raw_fd(), name.as_mut_ptr(), name.len()) == 0 };
    assert!(named);
    // SAFETY: `ptsname_r` ended the name with a zero.
    let side = open(unsafe { CStr::from_ptr(name.as_ptr()) }.to_str().unwrap());
    command.stdin(side.try_clone().unwrap()).stdout(side.try_clone().unwrap()).stderr(side);
    // SAFETY: system calls only, between fork and exec.
    unsafe {
        command.pre_exec(|| if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
    (terminal, command.spawn().unwrap())
}

#[test]
fn closing_the_terminal_that_nier_run_leads_ends_the_command() {
    let bench = Bench::new();
    let (mut terminal, child) = leading_a_terminal(bench.sh("echo ready; exec sleep 8"));
    let mut child = Ended(child);
    let (mut shown, mut byte) = (Vec::new(), [0u8]);
    while !text(&shown).contains("ready") {
        terminal.read_exact(&mut byte).unwrap();
        shown.push(byte[0]);
    }
    drop(terminal);
    let closed = Instant::now();
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(closed.elapsed() < Duration::from_secs(5), "the command outlived its terminal");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.signal(), Some(1), "{status}");
}

#[test]
fn what_the_caller_ignores_the_command_ignores_too() {
    let ignored = |bench: &Bench, how: &str, held: bool| {
        let mut command = Command::new("env");
        bench.with_env(&mut command).args([how, NIER, "run", "--", "grep", "SigIgn", "/proc/self/status"]);
        if !held {
            command.env_remove("NIER_RUN_DIR");
        }
        let out = output(command);
        assert!(out.status.success(), "{}", text(&out.stderr));
        u64::from_str_radix(text(&out.stdout).split_whitespace().nth(1).unwrap(), 16).unwrap()
    };
    let (pipe, chld) = (1 << 12, 1 << 16);
    for held in [true, false] {
        assert_eq!(ignored(&Bench::new(), "--ignore-signal=PIPE", held) & (pipe | chld), pipe, "held {held}");
        assert_eq!(ignored(&Bench::new(), "--ignore-signal=CHLD", held) & (pipe | chld), chld, "held {held}");
        assert_eq!(ignored(&Bench::new(), "--default-signal=PIPE", held) & (pipe | chld), 0, "held {held}");
    }
}

#[test]
fn a_caller_that_ignores_its_children_still_gets_the_exit_code() {
    let bench = Bench::new();
    let mut command = Command::new("env");
    bench.with_env(&mut command).args(["--ignore-signal=CHLD", NIER, "run", "--", "sh", "-c", "exit 3"]);
    let out = output(command);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert_eq!(bench.record().end.unwrap().code, 3);
}

#[test]
fn a_command_started_by_nohup_survives_a_hang_up() {
    let bench = Bench::new();
    let mut command = Command::new("nohup");
    bench.with_env(&mut command).args([NIER, "run", "--", "sh", "-c", "echo ready; sleep 1; grep SigIgn /proc/self/status"]);
    let (mut child, mut out) = started(command);
    send(&child, Signal::HUP);
    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let ignored = u64::from_str_radix(rest.split_whitespace().nth(1).unwrap(), 16).unwrap();
    assert_eq!(ignored & 1, 1, "{rest}");
}

#[test]
fn a_nested_command_is_part_of_the_first() {
    let bench = Bench::new();
    let out = output(bench.command(&[NIER, "run", "--", "sh", "-c", "exit 4"]));
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert_eq!(bench.record().end.unwrap().code, 4);
}

#[test]
fn without_the_switch_nier_run_becomes_the_command() {
    let cases: [fn(&mut Command, &Path); 4] = [
        |c, _| {
            c.env_remove("NIER_RUN_DIR");
        },
        |c, _| {
            c.env_remove("NIER_WORKER_TOKEN");
        },
        |c, _| {
            c.env("NIER_WORKER_TOKEN", "");
        },
        |_, dir| std::fs::remove_file(dir.join("on")).unwrap(),
    ];
    for case in cases {
        let bench = Bench::new();
        let mut command = bench.sh("echo $$");
        case(&mut command, bench.dir.path());
        let child = command.stdout(Stdio::piped()).spawn().unwrap();
        let pid = child.id();
        assert_eq!(text(&child.wait_with_output().unwrap().stdout), format!("{pid}\n"));
        assert_eq!(bench.files(), Vec::<PathBuf>::new());
    }
}

#[test]
fn without_a_bus_the_command_runs_and_the_record_says_why() {
    let bench = Bench::new();
    let mut command = bench.sh("ulimit -t 1; (while :; do :; done); exit 5");
    command.env_remove("XDG_RUNTIME_DIR").env_remove("DBUS_SESSION_BUS_ADDRESS");
    let out = output(command);
    assert_eq!(out.status.code(), Some(5), "{}", text(&out.stderr));
    let end = bench.record().end.unwrap();
    assert!(end.why.is_some(), "{end:?}");
    assert!(end.usage.cpu_ms.unwrap() > 800, "{end:?}");
    assert_eq!((end.usage.peak, end.usage.peak_full, end.left), (None, None, 0));
}

#[test]
fn a_systemd_that_does_not_answer_holds_the_command_a_few_seconds_at_most() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let folder = tempfile::tempdir().unwrap();
    // Written by another process: a program this one still holds open for writing would not start.
    let made = Command::new("sh").args(["-c", r#"printf '#!/bin/sh\nexec sleep 60\n' > "$0/busctl" && chmod 755 "$0/busctl""#]).arg(folder.path()).status().unwrap();
    assert!(made.success());
    let mut command = bench.sh("echo started");
    command.env("PATH", format!("{}:{}", folder.path().display(), std::env::var("PATH").unwrap()));
    let start = Instant::now();
    let out = output(command);
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    assert_eq!(text(&out.stdout), "started\n");
    assert_eq!(text(&out.stderr), "");
    assert_eq!(bench.record().end.unwrap().why.as_deref(), Some("busctl: no answer in 3 s"));
}

#[test]
fn a_record_that_cannot_be_written_never_stops_the_command() {
    let bench = Bench::new();
    std::fs::set_permissions(bench.dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = output(bench.sh("echo ran; exit 6"));
    std::fs::set_permissions(bench.dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let said = text(&out.stderr);
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(6), "ran\n"), "{said}");
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(said.starts_with("nier run: not recorded: "), "{said}");
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
}

/// A service of the user's systemd that stands for the caller: stopped and its processes ended on drop.
struct Caller {
    unit: String,
    folder: tempfile::TempDir,
}

impl Caller {
    /// Runs `script` in the unit: `$0` is `nier`, `$1` the file where the processes to watch put their numbers.
    fn start(bench: &Bench, name: &str, stop_limit: &str, script: &str) -> Caller {
        let caller = Caller { unit: format!("nier-run-test-{}-{name}.service", std::process::id()), folder: tempfile::tempdir().unwrap() };
        let made = Command::new("systemd-run")
            // Without the last option, systemd rewrites each `$` of the script.
            .args(["--user", "--quiet", "--collect", "--unit", &caller.unit, "-p", &format!("TimeoutStopSec={stop_limit}"), "-p", "RuntimeMaxSec=60", "--expand-environment=no"])
            .arg(format!("--setenv=NIER_RUN_DIR={}", bench.dir.path().display()))
            .arg(format!("--setenv=NIER_WORKER_TOKEN={TOKEN}"))
            .args(["--", "sh", "-c", script, NIER])
            .arg(caller.folder.path().join("pids"))
            .status()
            .unwrap();
        assert!(made.success());
        caller
    }

    fn stop(&self) {
        let stopped = Command::new("systemctl").args(["--user", "stop", &self.unit]).status().unwrap();
        assert!(stopped.success());
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        let _ = Command::new("systemctl").args(["--user", "stop", &self.unit]).stderr(Stdio::null()).status();
        for pid in numbers(&self.folder.path().join("pids")) {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

fn numbers(file: &Path) -> Vec<Pid> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().filter_map(|l| Pid::from_raw(l.parse().ok()?)).collect()
}

/// Waits for `count` numbers in the file.
fn watched(file: &Path, count: usize) -> Vec<Pid> {
    let start = Instant::now();
    loop {
        let found = numbers(file);
        if found.len() >= count {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{found:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: Pid) -> bool {
    nier::platform::proc::start_time(pid.as_raw_nonzero().get() as u32).is_some()
}

fn all_end(pids: &[Pid]) {
    let start = Instant::now();
    while pids.iter().any(|&p| alive(p)) {
        if start.elapsed() > Duration::from_secs(10) {
            let left: Vec<Pid> = pids.iter().copied().filter(|&p| alive(p)).collect();
            for &pid in &left {
                let _ = kill_process(pid, Signal::KILL);
            }
            panic!("still alive after 10 s: {left:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A command and a process it starts, both writing their numbers.
const TREE: &str = r#"echo $$ >> "$0"; sleep 60 & echo $! >> "$0"; wait"#;

#[test]
fn stopping_the_caller_s_unit_stops_the_command() {
    if !has_user_systemd() {
        return;
    }
    // As the unit's main process, and as the child of a shell, which systemd does not follow out of the unit.
    let cases = [("stop-main", format!(r#"exec "$0" run -- sh -c '{TREE}' "$1""#)), ("stop-child", format!(r#""$0" run -- sh -c '{TREE}' "$1"; true"#))];
    for (name, script) in cases {
        let bench = Bench::new();
        let caller = Caller::start(&bench, name, "90", &script);
        let pids = watched(&caller.folder.path().join("pids"), 2);
        caller.stop();
        all_end(&pids);
    }
}

#[test]
fn a_caller_that_does_not_wait_leaves_nothing_behind() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let script = format!(r#"trap '' TERM; "$0" run -- sh -c 'trap "" TERM; {TREE}' "$1"; sleep 60"#);
    let caller = Caller::start(&bench, "short", "1", &script);
    let pids = watched(&caller.folder.path().join("pids"), 2);
    caller.stop();
    all_end(&pids);
}

#[test]
fn what_a_finished_command_left_stops_with_the_caller_s_unit() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let script = r#""$0" run -- sh -c 'sleep 60 & echo $! >> "$0"' "$1"; echo $$ >> "$1"; exec sleep 60"#;
    let caller = Caller::start(&bench, "left", "90", script);
    let pids = watched(&caller.folder.path().join("pids"), 2);
    assert!(alive(pids[0]));
    caller.stop();
    all_end(&pids);
}

#[test]
fn stopping_the_caller_s_unit_asks_every_process_of_the_command_to_end() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let script = r#"cat > "$1.sh" <<'END'
sh -c 'trap "echo term > \"$1.term\"; exit 0" TERM; echo $$ >> "$1"; i=0; while [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done' x "$1" &
echo $$ >> "$1"; wait
END
exec "$0" run -- sh "$1.sh" "$1""#;
    let caller = Caller::start(&bench, "term", "90", script);
    let file = caller.folder.path().join("pids");
    let pids = watched(&file, 2);
    caller.stop();
    all_end(&pids);
    assert_eq!(std::fs::read_to_string(caller.folder.path().join("pids.term")).unwrap(), "term\n");
}

#[test]
fn killing_nier_run_leaves_nothing_behind() {
    if !has_user_systemd() {
        return;
    }
    let bench = Bench::new();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("pids");
    let mut command = bench.sh(TREE);
    command.arg(&file);
    let mut child = command.spawn().unwrap();
    let pids = watched(&file, 2);
    send(&child, Signal::KILL);
    child.wait().unwrap();
    all_end(&pids);
}

fn full() -> std::fs::File {
    std::fs::File::options().write(true).open("/dev/full").unwrap()
}

#[test]
fn a_message_that_cannot_be_written_never_stops_the_command() {
    let bench = Bench::new();
    std::fs::set_permissions(bench.dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = bench.sh("echo ran; exit 6").stderr(full()).output().unwrap();
    std::fs::set_permissions(bench.dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(6), "ran\n"));
    let missing = bench.command(&["nier-no-such-program"]).stderr(full()).status().unwrap();
    assert_eq!(missing.code(), Some(127));
    let usage = Command::new(NIER).arg("run").stderr(full()).status().unwrap();
    assert_eq!(usage.code(), Some(2));
}

/// A limit of 0 on the size of files stands for a full disk: each write to a file fails.
#[test]
fn a_disk_that_takes_nothing_never_stops_the_command() {
    let bench = Bench::new();
    let mut command = Command::new("sh");
    bench.with_env(&mut command).args(["-c", r#"ulimit -f 0; exec "$0" run -- sh -c 'echo ran; exit 6'"#, NIER]);
    let out = output(command);
    let said = text(&out.stderr);
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(6), "ran\n"), "{said}");
    assert!(said.starts_with("nier run: not recorded: ") && said.lines().count() == 1, "{said}");
}

/// The processes of the watchdog's group, beside the group of the command.
fn watchdogs(job: &str) -> Vec<Pid> {
    let path = job.trim().trim_start_matches("0::").trim_start_matches('/').strip_suffix("/job").unwrap().to_string();
    numbers(&Path::new("/sys/fs/cgroup").join(path).join("sup/cgroup.procs"))
}

#[test]
fn a_watchdog_that_dies_is_replaced_and_nothing_is_said() {
    if !has_user_systemd() {
        return;
    }
    for killed in [false, true] {
        let bench = Bench::new();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("pids");
        let mut command = bench.sh(r#"cat /proc/self/cgroup; echo $$ >> "$0"; sleep 2 & echo $! >> "$0"; wait"#);
        command.arg(&file).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = Ended(command.spawn().unwrap());
        let job = line(child.0.stdout.as_mut().unwrap());
        let pids = watched(&file, 2);
        let first = watchdogs(&job);
        assert_eq!(first.len(), 1, "{job}");
        kill_process(first[0], Signal::KILL).unwrap();
        let start = Instant::now();
        while watchdogs(&job).iter().all(|p| *p == first[0]) {
            assert!(start.elapsed() < Duration::from_secs(5), "no new watchdog");
            std::thread::sleep(Duration::from_millis(20));
        }
        if killed {
            std::thread::sleep(Duration::from_millis(100));
            send(&child.0, Signal::KILL);
            all_end(&pids);
        } else {
            let mut said = String::new();
            child.0.stderr.take().unwrap().read_to_string(&mut said).unwrap();
            assert_eq!((child.0.wait().unwrap().code(), said.as_str()), (Some(0), ""));
        }
    }
}

#[test]
fn a_server_started_on_purpose_survives_the_end_of_nier_run() {
    let server = r#"sh -c 'echo $$ > "$0"; exec sleep 30' "$1""#;
    for start in [format!("{server} >/dev/null 2>&1 &"), format!("nohup {server} >/dev/null 2>&1 &"), format!("setsid {server} >/dev/null 2>&1 &"), format!("setsid -f {server} >/dev/null 2>&1")] {
        let bench = Bench::new();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("pid");
        let mut command = bench.sh(&format!(r#"{start}
i=0; while [ ! -s "$1" ] && [ $i -lt 200 ]; do sleep 0.05; i=$((i+1)); done"#));
        command.arg("sh").arg(&file);
        assert!(output(command).status.success(), "{start}");
        let pid = watched(&file, 1)[0];
        std::thread::sleep(Duration::from_millis(300));
        let lives = alive(pid);
        let group = std::fs::read_to_string(format!("/proc/{}/cgroup", pid.as_raw_nonzero())).unwrap_or_default();
        let _ = kill_process(pid, Signal::KILL);
        assert!(lives, "{start}");
        assert_eq!(group, std::fs::read_to_string("/proc/self/cgroup").unwrap(), "{start}");
    }
}

#[test]
fn nier_run_takes_its_place_in_a_pipeline() {
    for (pipeline, shown) in [
        (r#""$0" run -- yes | head -n1; echo ${PIPESTATUS[0]}"#, "y\n141\n"),
        (r#"printf 'a\nb\n' | "$0" run -- head -n1; echo ${PIPESTATUS[1]}"#, "a\n0\n"),
        (r#""$0" run -- printf 'one\ntwo\n' | "$0" run -- wc -l; echo ${PIPESTATUS[*]}"#, "2\n0 0\n"),
    ] {
        let bench = Bench::new();
        let mut command = Command::new("bash");
        bench.with_env(&mut command).args(["-c", pipeline, NIER]);
        let out = output(command);
        assert_eq!((text(&out.stdout).as_str(), text(&out.stderr).as_str()), (shown, ""), "{pipeline}");
        assert!(!bench.files().is_empty());
    }
}
