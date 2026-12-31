//! `nier run -- PROGRAM`: the command as it would run by itself, with what it took written beside.

use crate::platform::{proc, run};
use crate::services::run_records::{self, End, Record};
use crate::services::workers::token_hash;
use crate::util::time::now_ms;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: nier run -- PROGRAM [ARGUMENT...]";
const PARENT: &str = "NIER_RUN_PARENT";

#[derive(Debug, PartialEq)]
pub enum How {
    Direct,
    Held { dir: PathBuf, token: String },
}

pub fn parse(args: &[OsString]) -> Result<Vec<OsString>, &'static str> {
    match args.split_first() {
        Some((first, command)) if first == "--" && !command.is_empty() => Ok(command.to_vec()),
        _ => Err(USAGE),
    }
}

pub fn how(var: &dyn Fn(&str) -> Option<OsString>, on: &dyn Fn(&Path) -> bool, alive: &dyn Fn(u32, u64) -> bool) -> How {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    let (Some(dir), Some(token)) = (set("NIER_RUN_DIR"), set("NIER_WORKER_TOKEN")) else { return How::Direct };
    let dir = PathBuf::from(dir);
    // A dead parent does not count: what an old command left running still has its commands tracked.
    let nested = set(PARENT).and_then(|p| parent(&p)).is_some_and(|(pid, start)| alive(pid, start));
    if nested || !on(&dir) {
        return How::Direct;
    }
    How::Held { dir, token: token.to_string_lossy().into_owned() }
}

fn parent(value: &OsStr) -> Option<(u32, u64)> {
    let (pid, start) = value.to_str()?.split_once('-')?;
    Some((pid.parse().ok()?, start.parse().ok()?))
}

pub fn run() -> i32 {
    let args: Vec<OsString> = std::env::args_os().skip(2).collect();
    let argv = match parse(&args) {
        Ok(argv) => argv,
        Err(usage) => {
            say(usage);
            return 2;
        }
    };
    let alive = |pid, start| proc::start_time(pid) == Some(start);
    match how(&|name| std::env::var_os(name), &run_records::on, &alive) {
        How::Direct => run::direct(&mut command(&argv)).unwrap_or_else(|e| refused(&argv[0], &e)),
        How::Held { dir, token } => held(&dir, &token, &argv),
    }
}

fn command(argv: &[OsString]) -> Command {
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    command
}

// Never `eprintln!`: it panics when stderr cannot be written, and nothing of Nier's may stop the command.
fn say(line: impl Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

fn refused(program: &OsStr, error: &io::Error) -> i32 {
    say(format_args!("nier run: cannot start {}: {error}", program.to_string_lossy()));
    if error.kind() == io::ErrorKind::NotFound { 127 } else { 126 }
}

fn held(dir: &Path, token: &str, argv: &[OsString]) -> i32 {
    let queued = now_ms();
    let pid = std::process::id();
    let mut group = run::Group::enter(&format!("{queued}-{pid}"));
    // Not before: until the command starts, a signal must end this process.
    group.hold();
    let start = proc::start_time(pid).unwrap_or_default();
    let written = record(dir, token, argv, queued, start).inspect_err(|e| say(format_args!("nier run: not recorded: {e}")));
    let mut record = written.ok().filter(|record| save(dir, record));
    let parent = format!("{pid}-{start}");
    let spawned = group.spawn(&|| {
        let mut command = command(argv);
        command.env(PARENT, &parent);
        command
    });
    let outcome = match spawned {
        Ok(child) => group.wait(child, &|e| say(format_args!("nier run: signal not passed on: {e}"))).map_err(|e| {
            say(format_args!("nier run: {e}"));
            1
        }),
        Err(e) => Err(refused(&argv[0], &e)),
    };
    let code = outcome.as_ref().map_or_else(|code| *code, |status| run::code(*status));
    // Read before the group is let go.
    if let Some(record) = &mut record {
        record.end = Some(End { at: now_ms(), code, usage: group.usage(), left: group.left(), why: group.why().map(str::to_string) });
    }
    if let Err(e) = group.release() {
        say(format_args!("nier run: what the command left stays outside its caller's unit: {e}"));
    }
    if let Some(record) = &record {
        save(dir, record);
    }
    outcome.map_or_else(|code| code, run::end)
}

fn record(dir: &Path, token: &str, argv: &[OsString], queued: i64, start: u64) -> io::Result<Record> {
    let key = run_records::key(dir)?;
    let pid = std::process::id();
    let folder = std::env::current_dir().unwrap_or_default();
    let argv: Vec<String> = argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    Ok(Record {
        v: 1,
        id: format!("{queued}-{pid}"),
        worker: token_hash(token),
        pid,
        start,
        program: nier_runner::words::program(&argv),
        words_hash: run_records::keyed(&key, nier_runner::words::words(&argv).as_bytes()),
        folder: run_records::keyed(&key, folder.as_os_str().as_encoded_bytes()),
        queued,
        started: now_ms(),
        end: None,
    })
}

fn save(dir: &Path, record: &Record) -> bool {
    run_records::write(dir, record).inspect_err(|e| say(format_args!("nier run: not recorded: {e}"))).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_program_comes_after_two_dashes() {
        assert_eq!(parse(&args(&["--", "cargo", "test", "--", "-q"])), Ok(args(&["cargo", "test", "--", "-q"])));
        for bad in [&[][..], &["--"], &["cargo"], &["-x", "--", "cargo"]] {
            assert_eq!(parse(&args(bad)), Err(USAGE), "{bad:?}");
        }
    }

    fn chosen(vars: &[(&str, &str)], on: bool, alive: bool) -> How {
        let var = |name: &str| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| OsString::from(v));
        how(&var, &|_| on, &|pid, start| alive && (pid, start) == (12, 34))
    }

    #[test]
    fn each_reason_to_run_the_command_directly() {
        let full = [("NIER_RUN_DIR", "/r"), ("NIER_WORKER_TOKEN", "t")];
        let held = How::Held { dir: "/r".into(), token: "t".into() };
        assert_eq!(chosen(&full, true, false), held);
        assert_eq!(chosen(&full, false, false), How::Direct);
        assert_eq!(chosen(&full[..1], true, false), How::Direct);
        assert_eq!(chosen(&full[1..], true, false), How::Direct);
        assert_eq!(chosen(&[("NIER_RUN_DIR", ""), full[1]], true, false), How::Direct);
        assert_eq!(chosen(&[full[0], ("NIER_WORKER_TOKEN", "")], true, false), How::Direct);
        let nested = [full[0], full[1], (PARENT, "12-34")];
        assert_eq!(chosen(&nested, true, true), How::Direct);
        assert_eq!(chosen(&nested, true, false), held);
        assert_eq!(chosen(&[full[0], full[1], (PARENT, "junk")], true, true), held);
    }
}
