use super::{Holder, Holders, How, Scan, is_cargo_family};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Cwd,
    /// Every file `lsof` shows mapped on macOS, the program among them.
    Text,
    Mapped,
    Open,
}

#[derive(Debug, Default, PartialEq)]
struct Listed {
    pid: u32,
    comm: String,
    files: Vec<(Kind, PathBuf)>,
}

#[derive(Default)]
struct Described {
    program: Option<PathBuf>,
    args: Vec<String>,
    env: Vec<String>,
}

fn hex(digits: Option<&[u8]>) -> Option<u8> {
    u8::from_str_radix(std::str::from_utf8(digits?).ok()?, 16).ok()
}

/// `lsof` writes what is not printable ASCII as `\xHH`, `\n` and the like.
fn unescaped(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        let (byte, read) = match (field[i], field.get(i + 1)) {
            (b'\\', Some(b'\\')) => (b'\\', 2),
            (b'\\', Some(b'b')) => (8, 2),
            (b'\\', Some(b'f')) => (12, 2),
            (b'\\', Some(b'n')) => (b'\n', 2),
            (b'\\', Some(b'r')) => (b'\r', 2),
            (b'\\', Some(b't')) => (b'\t', 2),
            (b'\\', Some(b'x')) => hex(field.get(i + 2..i + 4)).map_or((b'\\', 1), |b| (b, 4)),
            (byte, _) => (byte, 1),
        };
        out.push(byte);
        i += read;
    }
    out
}

/// The output of `lsof -F pcfn`: one field per line, a process then each of its files.
fn parse(output: &[u8]) -> Vec<Listed> {
    let mut all: Vec<Listed> = Vec::new();
    let mut kind = None;
    for line in output.split(|b| *b == b'\n') {
        let Some((id, value)) = line.split_first() else { continue };
        if *id == b'p' {
            kind = None;
            let pid = std::str::from_utf8(value).ok().and_then(|v| v.parse().ok());
            all.extend(pid.map(|pid| Listed { pid, ..Listed::default() }));
            continue;
        }
        let Some(process) = all.last_mut() else { continue };
        match id {
            b'c' => process.comm = String::from_utf8_lossy(&unescaped(value)).into_owned(),
            b'f' => {
                kind = match value {
                    b"cwd" => Some(Kind::Cwd),
                    b"txt" => Some(Kind::Text),
                    b"mem" => Some(Kind::Mapped),
                    _ if value.first().is_some_and(u8::is_ascii_digit) => Some(Kind::Open),
                    _ => None,
                }
            }
            b'n' => {
                if let Some(kind) = kind.take().filter(|_| value.starts_with(b"/")) {
                    process.files.push((kind, std::ffi::OsString::from_vec(unescaped(value)).into()));
                }
            }
            _ => {}
        }
    }
    all
}

fn listing(program: &str, uid: u32) -> io::Result<Vec<u8>> {
    let out = Command::new(program)
        .args(["-n", "-P", "-w", "-u", &uid.to_string(), "-F", "pcfn"])
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .output()?;
    // A killed `lsof` has listed only a part.
    if out.stdout.is_empty() || out.status.code().is_none() {
        return Err(io::Error::other(format!("{program} listed nothing usable: {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())));
    }
    Ok(out.stdout)
}

fn found(mut listed: Vec<Listed>, scope: &Path, paths: &[PathBuf], describe: &dyn Fn(u32) -> Described) -> Holders {
    let mut out = Holders::default();
    listed.sort_by_key(|p| p.pid);
    // Nier holds cargo's locks itself while it checks a folder.
    listed.retain(|p| p.pid != std::process::id());
    for process in listed {
        let what = describe(process.pid);
        // The name `lsof` gives may be cut short.
        let named = what.args.first().and_then(|a| Path::new(a).file_name()).map(|n| n.to_string_lossy().trim_start_matches('-').to_string());
        let comm = named.unwrap_or(process.comm);
        let mut scan = Scan { scope, paths, hits: Default::default() };
        let mut cwd = None;
        for (kind, file) in &process.files {
            let how = match kind {
                Kind::Cwd => {
                    cwd = Some(file.as_path());
                    How::Cwd
                }
                Kind::Text if what.program.as_ref() == Some(file) => How::Exe,
                Kind::Text | Kind::Mapped => How::Map,
                Kind::Open => How::OpenFile,
            };
            scan.link(file, how);
        }
        if is_cargo_family(&comm) {
            scan.cargo(&comm, cwd, &what.args, &what.env);
        }
        for (i, how) in scan.hits {
            out.held.entry(paths[i].clone()).or_insert_with(|| Holder { pid: process.pid, comm: comm.clone(), how });
        }
    }
    out
}

#[cfg(target_os = "macos")]
pub fn holders(_proc_root: &Path, scope: &Path, paths: &[PathBuf]) -> io::Result<Holders> {
    use crate::platform::proc;
    let listed = parse(&listing("/usr/sbin/lsof", unsafe { libc::getuid() })?);
    let describe = |pid| {
        let (args, env) = proc::args_env(pid).unwrap_or_default();
        Described { program: proc::exe(pid).ok(), args, env }
    };
    Ok(found(listed, scope, paths, &describe))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LSOF: &[u8] = b"p5\ncsleep\nfcwd\nn/s/t/debug\nftxt\nn/bin/sleep\nftxt\nn/s/t/lib.so\nf0\nn/dev/null\nf1\nn->0x1f\nf3\nn/s/t/a\\xc3\\xa9 \\\\x\nfrtd\nn/\np9\nccargo\nfcwd\nn/s\n";

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    fn plain(pid: u32) -> Described {
        Described { program: (pid == 5).then(|| "/bin/sleep".into()), ..Described::default() }
    }

    #[test]
    fn the_fields_give_each_process_its_folder_files_and_maps() {
        let listed = parse(LSOF);
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[0].pid, listed[0].comm.as_str()), (5, "sleep"));
        let files: Vec<(Kind, &str)> = listed[0].files.iter().map(|(k, p)| (*k, p.to_str().unwrap())).collect();
        assert_eq!(files, [(Kind::Cwd, "/s/t/debug"), (Kind::Text, "/bin/sleep"), (Kind::Text, "/s/t/lib.so"), (Kind::Open, "/dev/null"), (Kind::Open, "/s/t/aé \\x")]);
        assert_eq!(listed[1], Listed { pid: 9, comm: "cargo".into(), files: vec![(Kind::Cwd, "/s".into())] });
        assert!(parse(b"cx\nn/y\n").is_empty());
    }

    #[test]
    fn a_folder_is_held_by_the_strongest_use_of_the_first_process() {
        let held = |folder: &str| found(parse(LSOF), Path::new("/s"), &paths(&[folder]), &plain).held.remove(Path::new(folder)).map(|h| (h.pid, h.comm, h.how));
        assert_eq!(held("/s/t"), Some((5, "sleep".into(), How::OpenFile)));
        assert_eq!(held("/s/t/debug"), Some((5, "sleep".into(), How::Cwd)));
        assert_eq!(held("/s/t/lib.so"), Some((5, "sleep".into(), How::Map)));
        assert_eq!(held("/s/other"), None);
    }

    #[test]
    fn a_file_under_text_is_the_program_only_when_it_is_the_program() {
        let out = b"p7\ncx\nftxt\nn/s/t/x\n";
        let as_program = |program: Option<&str>| {
            let describe = |_: u32| Described { program: program.map(PathBuf::from), ..Described::default() };
            found(parse(out), Path::new("/s"), &paths(&["/s/t"]), &describe).held[Path::new("/s/t")].how
        };
        assert_eq!(as_program(Some("/s/t/x")), How::Exe);
        assert_eq!(as_program(Some("/bin/y")), How::Map);
        assert_eq!(as_program(None), How::Map);
    }

    #[test]
    fn the_arguments_and_environment_name_a_cargo_target_and_the_full_name_of_the_tool() {
        let out = b"p9\ncrust-anal\nfcwd\nn/elsewhere\n";
        let how = |args: &[&str], env: &[&str]| {
            let describe = |_: u32| Described { program: None, args: args.iter().map(|a| a.to_string()).collect(), env: env.iter().map(|a| a.to_string()).collect() };
            found(parse(out), Path::new("/s"), &paths(&["/s/t"]), &describe).held.remove(Path::new("/s/t")).map(|h| (h.comm, h.how))
        };
        assert_eq!(how(&["/x/bin/cargo", "build"], &["CARGO_TARGET_DIR=/s/t"]), Some(("cargo".into(), How::Env)));
        assert_eq!(how(&["rust-analyzer", "--target-dir=/s/t"], &[]), Some(("rust-analyzer".into(), How::Arg)));
        assert_eq!(how(&["bash", "--target-dir=/s/t"], &["CARGO_TARGET_DIR=/s/t"]), None);
    }

    #[test]
    fn nier_itself_holds_nothing() {
        let out = format!("p{}\ncnier\nfcwd\nn/s/t\n", std::process::id());
        assert!(found(parse(out.as_bytes()), Path::new("/s"), &paths(&["/s/t"]), &plain).held.is_empty());
    }

    #[test]
    fn a_listing_that_fails_is_an_error_and_never_an_empty_list() {
        assert!(listing("/nonexistent/lsof", 0).is_err());
        assert!(listing("false", 0).is_err());
        assert!(listing("true", 0).is_err());
        assert!(!listing("echo", 0).unwrap().is_empty());
    }
}
