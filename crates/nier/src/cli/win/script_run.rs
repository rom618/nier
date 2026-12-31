//! `nier script-run`: what the bash wrapper does on Linux, for the Run button of a script.
use crate::platform::files::rename_retrying;
use crate::platform::shell::{DISMISSED_CODE, DISMISSED_LINE, Execute, invocation, mark_utf8, open_log, shell_execute};
use crate::platform::term::process::user_environment;
use anyhow::{Context, bail};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{SetConsoleCP, SetConsoleOutputCP};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};

/// The code of a run whose script did not start.
pub const CANNOT_START: i32 = 127;
const UTF8_PAGE: u32 = 65001;

#[derive(Default)]
struct Args {
    end: Option<PathBuf>,
    log: PathBuf,
    elevate: bool,
    elevated: bool,
    elevator: Option<PathBuf>,
    script: PathBuf,
}

fn parse(mut given: impl Iterator<Item = OsString>) -> anyhow::Result<Args> {
    let mut args = Args::default();
    while let Some(flag) = given.next() {
        let mut value = || given.next().map(PathBuf::from).context("an option of script-run has no value");
        match flag.to_str() {
            Some("--end") => args.end = Some(value()?),
            Some("--log") => args.log = value()?,
            Some("--elevator") => args.elevator = Some(value()?),
            Some("--elevate") => args.elevate = true,
            Some("--elevated") => args.elevated = true,
            Some("--") => {
                args.script = value()?;
                return Ok(args);
            }
            _ => bail!("unknown option of script-run: {}", flag.to_string_lossy()),
        }
    }
    bail!("usage: nier script-run --end F --log L [--elevate] -- SCRIPT")
}

/// What cmd, PowerShell and most programs write in is the code page of their console.
fn utf8_console() {
    // SAFETY: both calls only take a number; without a console they fail and change nothing.
    if unsafe { SetConsoleCP(UTF8_PAGE) == 0 || SetConsoleOutputCP(UTF8_PAGE) == 0 } {
        println!("accents may not show: {}", io::Error::last_os_error());
    }
}

fn run_script(script: &Path, more: Option<&Path>, log: Option<&File>) -> io::Result<i32> {
    mark_utf8(more.unwrap_or(script))?;
    let mut command = invocation(script, more)?;
    if let Some(log) = log {
        command.stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log.try_clone()?));
    }
    Ok(command.status()?.code().unwrap_or(1))
}

/// The parameters of the elevated `nier`: paths only, which hold no quote and do not end with a backslash.
pub fn elevation_parameters(log: &Path, script: &Path) -> OsString {
    let mut line = OsString::from("script-run --elevated --log \"");
    line.push(log);
    line.push("\" -- \"");
    line.push(script);
    line.push("\"");
    line
}

/// Leaves this process with the environment of the user, without what the server holds.
fn keep_only_the_user_environment() -> io::Result<()> {
    let user = user_environment()?;
    for (name, _) in std::env::vars_os() {
        // SAFETY: Windows guards its environment; no thread of this command reads it meanwhile.
        unsafe { std::env::remove_var(name) };
    }
    for (name, value) in user.iter().filter(|(name, _)| !name.is_empty()) {
        // SAFETY: as above.
        unsafe { std::env::set_var(name, value) };
    }
    Ok(())
}

fn exit_code(process: &OwnedHandle) -> io::Result<i32> {
    let handle = process.as_raw_handle() as HANDLE;
    let mut code = 0;
    // SAFETY: the handle is a process of this one and `code` is a valid place.
    let read = unsafe {
        WaitForSingleObject(handle, INFINITE);
        GetExitCodeProcess(handle, &mut code)
    };
    if read == 0 { Err(io::Error::last_os_error()) } else { Ok(code as i32) }
}

fn elevate(args: &Args) -> io::Result<i32> {
    let program = std::env::current_exe()?;
    let cwd = std::env::current_dir()?;
    keep_only_the_user_environment()?;
    let parameters = elevation_parameters(&args.log, &args.script);
    let request = Execute { verb: "runas", file: &program, parameters: &parameters, cwd: Some(&cwd), hidden: true };
    match shell_execute(&request) {
        Err(e) if e.raw_os_error() == Some(DISMISSED_CODE as i32) => {
            println!("{DISMISSED_LINE}");
            Ok(DISMISSED_CODE as i32)
        }
        Err(e) => Err(e),
        Ok(process) => exit_code(&process.ok_or_else(|| io::Error::other("Windows gave no process for the elevated run"))?),
    }
}

/// The administrator side: it has no stream of its caller, so it writes into the log itself.
fn run_elevated(args: &Args) -> anyhow::Result<i32> {
    let mut log = open_log(&args.log)?;
    utf8_console();
    Ok(run_script(&args.script, None, Some(&log)).unwrap_or_else(|e| {
        let _ = io::Write::write_all(&mut log, format!("could not start: {e}\n").as_bytes());
        CANNOT_START
    }))
}

fn execute(args: &Args) -> io::Result<i32> {
    utf8_console();
    match &args.elevator {
        _ if args.elevate => {
            mark_utf8(&args.script)?;
            elevate(args)
        }
        Some(elevator) => run_script(elevator, Some(&args.script), None),
        None => run_script(&args.script, None, None),
    }
}

fn write_end(end: &Path, code: i32) -> io::Result<()> {
    let mut fresh = OsStr::to_os_string(end.as_os_str());
    fresh.push(".tmp");
    std::fs::write(&fresh, code.to_string())?;
    rename_retrying(Path::new(&fresh), end)
}

pub async fn run() -> anyhow::Result<()> {
    let args = parse(std::env::args_os().skip(2))?;
    if args.elevated {
        std::process::exit(run_elevated(&args)?);
    }
    let end = args.end.as_deref().context("script-run needs --end")?;
    let code = execute(&args).unwrap_or_else(|e| {
        println!("could not start: {e}");
        CANNOT_START
    });
    write_end(end, code)?;
    std::process::exit(code)
}
