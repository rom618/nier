pub use crate::platform::shared::ScriptRun;
use crate::platform::temp_file::TempFile;
use crate::platform::unix::SCRIPT_WRAPPER;
use crate::util::said::shown;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tokio::process::Child;

pub const DISMISSED_CODE: i64 = 126;
pub const DISMISSED_LINE: &str = "The administrator window was closed: nothing ran";
/// Why a script that needs administrator rights cannot start here.
pub const NO_ELEVATION: &str = shown!("no window can ask for the administrator password in this session; run the script in a terminal with sudo");

const OSASCRIPT: &str = "/usr/bin/osascript";

/// The paths are quoted by AppleScript itself, and the script's own code comes back as the output.
const AS_ADMINISTRATOR: &str = r#"on run argv
do shell script (quoted form of item 1 of argv) & " >> " & (quoted form of item 2 of argv) & " 2>&1; echo $?" with administrator privileges
end run"#;

/// `osascript` ends with 0 whatever the script's code was, and with another code when nothing ran.
const ADMINISTRATOR_WRAPPER: &str = r#"end=$1; log=$4; said=$("$2" -e "$3" "$5" "$log" 2>&1); code=$?
case $code:$said in
  0:*) code=${said##*$'\n'} ;;
  *"(-128)"*) printf '%s\n' "$6" >> "$log"; code=$7 ;;
  *) printf '%s\n' "$said" >> "$log" ;;
esac
printf %s "$code" > "$end.tmp" && mv "$end.tmp" "$end""#;

pub fn tar() -> Command {
    Command::new("tar")
}

/// What a command said.
pub fn said(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `text` as a command of the shell.
pub fn line(text: &str, _files: &Path) -> io::Result<(tokio::process::Command, Option<TempFile>)> {
    let mut command = tokio::process::Command::new("bash");
    command.arg("-c").arg(text).stdin(Stdio::null());
    Ok((command, None))
}

pub fn open_file(p: &Path) -> io::Result<()> {
    let mut child = tokio::process::Command::new("/usr/bin/open").arg(p).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// Whether Nier runs in the graphic session of the person, where windows can open.
fn in_graphic_session() -> bool {
    Command::new("/bin/launchctl").arg("managername").output().is_ok_and(|out| out.stdout.trim_ascii() == b"Aqua")
}

pub fn display_available() -> bool {
    in_graphic_session()
}

pub fn elevation_available() -> bool {
    in_graphic_session()
}

fn path_of(file: &File) -> io::Result<PathBuf> {
    let mut path = [0u8; libc::PATH_MAX as usize];
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let len = path.iter().position(|b| *b == 0).unwrap_or(path.len());
    Ok(OsStr::from_bytes(&path[..len]).into())
}

pub fn script(run: &ScriptRun<'_>) -> io::Result<Child> {
    script_with(run, OSASCRIPT, AS_ADMINISTRATOR)
}

fn script_with(run: &ScriptRun<'_>, osascript: &str, applescript: &str) -> io::Result<Child> {
    let mut command = tokio::process::Command::new("bash");
    if run.sudo {
        command.arg("-c").arg(ADMINISTRATOR_WRAPPER).arg("nier-script").arg(run.end).arg(osascript).arg(applescript);
        command.arg(path_of(run.log)?).arg(run.script).arg(DISMISSED_LINE).arg(DISMISSED_CODE.to_string());
    } else {
        command.arg("-c").arg(SCRIPT_WRAPPER).arg("nier-script").arg(run.end).arg(run.script);
    }
    if let Some(dir) = run.cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::from(run.log.try_clone()?)).stderr(Stdio::from(run.log.try_clone()?)).process_group(0);
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/bash\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The code and the log of one run.
    async fn run(dir: &Path, script: &Path, sudo: bool, osascript: &str, applescript: &str) -> (String, String) {
        let (end, log) = (dir.join("run.end"), dir.join("run.log"));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&log).unwrap();
        let run = ScriptRun { end: &end, script, sudo, pkexec: "pkexec", cwd: None, log: &file };
        script_with(&run, osascript, applescript).unwrap().wait().await.unwrap();
        let out = (std::fs::read_to_string(&end).unwrap(), std::fs::read_to_string(&log).unwrap());
        std::fs::remove_file(log).unwrap();
        out
    }

    #[tokio::test]
    async fn a_script_gives_its_code_and_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let script = program(dir.path(), "a b 'c' é.sh", "echo out; echo err >&2; exit 3");
        assert_eq!(run(dir.path(), &script, false, OSASCRIPT, AS_ADMINISTRATOR).await, ("3".into(), "out\nerr\n".into()));
        // The real AppleScript without the password it asks for: the quoting and the code are the same.
        let unprivileged = AS_ADMINISTRATOR.replace(" with administrator privileges", "");
        assert_eq!(run(dir.path(), &script, true, OSASCRIPT, &unprivileged).await, ("3".into(), "out\nerr\n".into()));
        println!("proved: 6 script paths with spaces, quotes and accents, code and log, through the AppleScript without its password");
    }

    #[test]
    fn the_administrator_script_compiles() {
        let dir = tempfile::tempdir().unwrap();
        let compiled = Command::new("/usr/bin/osacompile").arg("-o").arg(dir.path().join("a.scpt")).arg("-e").arg(AS_ADMINISTRATOR).status().unwrap();
        assert!(compiled.success());
        println!("proved: 6 administrator script compiles");
    }

    #[tokio::test]
    async fn a_closed_window_is_told_apart_from_another_failure() {
        let dir = tempfile::tempdir().unwrap();
        let script = program(dir.path(), "s.sh", "exit 0");
        let closed = program(dir.path(), "closed", "echo 'execution error: User canceled. (-128)' >&2; exit 1");
        let (code, log) = run(dir.path(), &script, true, closed.to_str().unwrap(), AS_ADMINISTRATOR).await;
        assert_eq!((code.as_str(), log.as_str()), ("126", format!("{DISMISSED_LINE}\n").as_str()));
        let broken = program(dir.path(), "broken", "echo 'execution error: no' >&2; exit 4");
        let (code, log) = run(dir.path(), &script, true, broken.to_str().unwrap(), AS_ADMINISTRATOR).await;
        assert_eq!((code.as_str(), log.as_str()), ("4", "execution error: no\n"));
        println!("proved: 6 closed or broken window told apart (stand-in osascript)");
    }
}
