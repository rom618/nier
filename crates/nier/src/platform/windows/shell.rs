pub use crate::platform::shared::ScriptRun;
use super::handle;
use crate::platform::line_script;
use crate::platform::temp_file::TempFile;
use crate::util::said::shown;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use tokio::process::Child;
use windows_sys::Win32::Foundation::{ERROR_NO_ASSOCIATION, HANDLE};
use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
use windows_sys::Win32::UI::Shell::{AssocIsDangerous, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

/// ERROR_CANCELLED, what the administrator prompt returns when the person says no.
pub const DISMISSED_CODE: i64 = 1223;
pub const DISMISSED_LINE: &str = "The Windows administrator prompt was refused";
/// Why a script that needs administrator rights cannot start here.
pub const NO_ELEVATION: &str = shown!("no polkit authentication agent runs in this session; run the script in a terminal with sudo");

/// Extensions whose "open" runs what the file holds.
const PROGRAMS: &[&str] = &[
    "appref-ms", "application", "bat", "cmd", "com", "cpl", "diagcab", "exe", "gadget", "hta", "inf", "jar", "js", "jse", "lnk", "msc", "msi", "msp", "mst", "pif", "pl", "ps1", "psm1", "py", "pyw", "pyz", "rb", "reg", "scf", "scr", "settingcontent-ms", "sh", "url", "vb", "vbe",
    "vbs", "website", "ws", "wsc", "wsf", "wsh",
];

const BOM: &[u8] = b"\xef\xbb\xbf";

static RUNNER: OnceLock<PathBuf> = OnceLock::new();

pub fn tar() -> Command {
    let mut command = Command::new(system_root().join("System32").join("tar.exe"));
    command.creation_flags(super::service::no_new_window());
    command
}

pub fn system_root() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    Open,
    /// A program or a script: its folder is shown with the file selected.
    Reveal,
    /// Windows' own "open with" chooser.
    Choose,
}

pub fn open_action(p: &Path) -> io::Result<OpenAction> {
    if p.is_dir() {
        return Ok(OpenAction::Open);
    }
    // A name without extension could be completed with one of a program beside it.
    let Some(extension) = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()) else { return Ok(OpenAction::Choose) };
    let listed = std::env::var("PATHEXT").unwrap_or_default().split(';').any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&extension));
    let dotted = handle::wide(OsStr::new(&format!(".{extension}")))?;
    // SAFETY: the name is NUL terminated.
    let dangerous = unsafe { AssocIsDangerous(dotted.as_ptr()) } != 0;
    Ok(if listed || dangerous || PROGRAMS.contains(&extension.as_str()) { OpenAction::Reveal } else { OpenAction::Open })
}

/// What `ShellExecuteExW` needs; `parameters` is empty for a document.
pub struct Execute<'a> {
    pub verb: &'a str,
    pub file: &'a Path,
    pub parameters: &'a OsStr,
    pub cwd: Option<&'a Path>,
    pub hidden: bool,
}

/// The new process, when Windows started one.
pub fn shell_execute(request: &Execute<'_>) -> io::Result<Option<OwnedHandle>> {
    let verb = handle::wide(OsStr::new(request.verb))?;
    let file = handle::wide(request.file.as_os_str())?;
    let parameters = handle::wide(request.parameters)?;
    let cwd = request.cwd.map(|d| handle::wide(d.as_os_str())).transpose()?;
    // SAFETY: the thread is initialised for the shell once or again, which both succeed.
    unsafe { CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
    // SAFETY: zero is a valid value of this plain structure.
    let mut info: SHELLEXECUTEINFOW = unsafe { zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.lpDirectory = cwd.as_ref().map_or(null(), |c| c.as_ptr());
    info.nShow = if request.hidden { SW_HIDE } else { SW_SHOWNORMAL };
    // SAFETY: the structure carries its size and its strings are alive and NUL terminated.
    handle::check(unsafe { ShellExecuteExW(&mut info) })?;
    if info.hProcess.is_null() { Ok(None) } else { handle::owned(info.hProcess).map(Some) }
}


pub fn open_file(p: &Path) -> io::Result<()> {
    let action = open_action(p)?;
    let path = p.to_path_buf();
    let open = move || {
        let run = |verb| shell_execute(&Execute { verb, file: &path, parameters: OsStr::new(""), cwd: None, hidden: false }).map(drop);
        match action {
            // Through the shell, which hands the explorer none of the handles of this process.
            OpenAction::Reveal => {
                let mut select = OsString::from("/select,\"");
                select.push(&path);
                select.push("\"");
                shell_execute(&Execute { verb: "open", file: &system_root().join("explorer.exe"), parameters: &select, cwd: None, hidden: false }).map(drop)
            }
            OpenAction::Choose => run("openas"),
            _ => run("open").or_else(|e| if e.raw_os_error() == Some(ERROR_NO_ASSOCIATION as i32) { run("openas") } else { Err(e) }),
        }
    };
    std::thread::spawn(open).join().map_err(|_| io::Error::other("opening the file failed"))?
}

/// Git's bash, never the one of WSL in System32.
fn git_bash() -> io::Result<PathBuf> {
    let installed = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| std::env::var_os(k)).map(|d| PathBuf::from(d).join("Git"));
    let own = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("Git"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path = std::env::split_paths(&path).filter(|d| d.join("git.exe").is_file()).filter_map(|d| d.parent().map(Path::to_path_buf));
    let found = installed.chain(own).chain(on_path).map(|git| git.join("bin").join("bash.exe")).find(|bash| bash.is_file());
    found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Git for Windows is not installed, and a .sh script needs its bash; write the script as .ps1"))
}

/// The program that runs `script`, followed by `more`.
pub fn invocation(script: &Path, more: Option<&Path>) -> io::Result<Command> {
    let extension = script.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mut command = match extension.as_str() {
        "ps1" => {
            let mut command = Command::new(system_root().join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
            // A PowerShell 7 parent leaves a module path that Windows PowerShell cannot load from.
            command.env_remove("PSModulePath").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(script);
            command.args(more);
            command
        }
        // cmd reads its command line its own way; a path taken from a variable is expanded once and stays quoted.
        "cmd" | "bat" => {
            let mut command = Command::new(system_root().join(r"System32\cmd.exe"));
            command.env("NIER_SCRIPT", script);
            let mut line = String::from(r#"/d /v:off /c ""%NIER_SCRIPT%""#);
            if let Some(more) = more {
                command.env("NIER_SCRIPT_ARGUMENT", more);
                line.push_str(r#" "%NIER_SCRIPT_ARGUMENT%""#);
            }
            line.push('"');
            command.raw_arg(line);
            command
        }
        "sh" => {
            let mut command = Command::new(git_bash()?);
            let forward = |p: &Path| p.to_string_lossy().replace('\\', "/");
            command.arg(forward(script)).args(more.map(forward));
            command
        }
        "exe" => {
            let mut command = Command::new(script);
            command.args(more);
            command
        }
        _ => return Err(io::Error::new(io::ErrorKind::Unsupported, "Nier on Windows runs .ps1, .cmd, .bat, .sh and .exe scripts")),
    };
    command.stdin(Stdio::null());
    Ok(command)
}

/// Windows PowerShell reads a script without a byte order mark in the ANSI code page.
pub fn mark_utf8(script: &Path) -> io::Result<()> {
    if !script.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1")) {
        return Ok(());
    }
    let text = std::fs::read(script)?;
    if text.starts_with(BOM) || text.is_ascii() || std::str::from_utf8(&text).is_err() {
        return Ok(());
    }
    std::fs::write(script, [BOM, &text].concat())
}

/// What a command said: its UTF-8 lines as they are, and the others, as PowerShell's own errors, read in the console's code page.
pub fn said(bytes: &[u8]) -> String {
    said_in(CP_OEMCP, bytes)
}

fn said_in(page: u32, bytes: &[u8]) -> String {
    let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
    lines.iter().enumerate().map(|(i, line)| said_line(page, line, i == 0, i + 1 == lines.len())).collect()
}

fn said_line(page: u32, line: &[u8], first: bool, last: bool) -> String {
    // A stream cut inside a character must not have a UTF-8 line read in the code page.
    let begun = if first { line.iter().take(3).take_while(|&&b| b & 0xC0 == 0x80).count() } else { 0 };
    let line_left = &line[begun..];
    match std::str::from_utf8(line_left) {
        Ok(text) => text.into(),
        Err(e) if last && e.error_len().is_none() => String::from_utf8_lossy(&line_left[..e.valid_up_to()]).into_owned(),
        Err(_) => from_page(page, line),
    }
}

fn from_page(page: u32, bytes: &[u8]) -> String {
    let length = bytes.len() as i32;
    // SAFETY: `bytes` is `length` long; with no buffer only the size is asked.
    let size = unsafe { MultiByteToWideChar(page, 0, bytes.as_ptr(), length, null_mut(), 0) };
    let mut wide = vec![0u16; size as usize];
    // SAFETY: the buffer is of the size given.
    unsafe { MultiByteToWideChar(page, 0, bytes.as_ptr(), length, wide.as_mut_ptr(), size) };
    String::from_utf16_lossy(&wide)
}

/// `text` as a command running a private Windows PowerShell script in `files`, which the caller keeps until the command ended: a
/// script PowerShell cannot parse could not remove itself.
pub fn line(text: &str, files: &Path) -> io::Result<(tokio::process::Command, Option<TempFile>)> {
    let script = TempFile::new(files, "line", "ps1", line_script::script(text).as_bytes())?;
    mark_utf8(script.path())?;
    let mut command = tokio::process::Command::from(invocation(script.path(), None)?);
    command.creation_flags(CREATE_NO_WINDOW);
    Ok((command, Some(script)))
}

pub fn display_available() -> bool {
    true
}

pub fn elevation_available() -> bool {
    true
}

/// The `nier.exe` that runs scripts when this program is not it, as in tests.
pub fn use_runner(program: &Path) {
    let _ = RUNNER.set(program.to_path_buf());
}

/// The log as a script gets it. Git's shell cannot write through a handle that may only append.
pub fn open_log(path: &Path) -> io::Result<File> {
    let mut log = OpenOptions::new().write(true).open(path)?;
    log.seek(SeekFrom::End(0))?;
    Ok(log)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    // SAFETY: the handle is open and the buffer is of the length given.
    let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle() as HANDLE, buffer.as_mut_ptr(), buffer.len() as u32, 0) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    let full = PathBuf::from(OsString::from_wide(&buffer[..length]));
    Ok(dunce::simplified(&full).to_path_buf())
}

/// The arguments of `nier script-run` for a run. `pkexec` other than the default stands in for the prompt.
pub fn runner_arguments(run: &ScriptRun<'_>, log: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec!["script-run".into(), "--end".into(), run.end.into(), "--log".into(), log.into()];
    if run.sudo && run.pkexec == "pkexec" {
        arguments.push("--elevate".into());
    } else if run.sudo {
        arguments.extend(["--elevator".into(), run.pkexec.into()]);
    }
    arguments.extend(["--".into(), run.script.into()]);
    arguments
}

/// `nier script-run`, outside the job of the server so that it outlives it.
pub fn script(run: &ScriptRun<'_>) -> io::Result<Child> {
    let runner = match RUNNER.get() {
        Some(runner) => runner.clone(),
        None => std::env::current_exe()?,
    };
    let mut command = tokio::process::Command::new(runner);
    let path = final_path(run.log)?;
    let log = open_log(&path)?;
    command.args(runner_arguments(run, &path));
    if let Some(dir) = run.cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log));
    let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    match command.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            tracing::warn!("this job does not let a script leave it: the script ends when the job does");
            command.creation_flags(flags).spawn()
        }
        started => started,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_is_not_utf8_is_read_in_the_code_page_and_a_utf8_one_stays() {
        assert_eq!(said_in(850, b"Au caract\x8are\r\nd\xc3\xa9j\xc3\xa0 \xe2\x82\xac\r\n"), "Au caract\u{e8}re\r\nd\u{e9}j\u{e0} \u{20ac}\r\n");
    }

    #[test]
    fn a_character_cut_at_either_end_is_left_out() {
        let whole = "\u{e9} d\u{e9}j\u{e0} \u{20ac}".as_bytes();
        assert_eq!(said_in(850, &whole[1..whole.len() - 1]), " d\u{e9}j\u{e0} ");
    }
}
