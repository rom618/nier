pub use super::unix::{config_dir, file_id, home, state_dir};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const AFTER: &str = "--after";

static RUNNING: OnceLock<Result<(u64, u64), String>> = OnceLock::new();

// The single-instance plugin would hand a relaunched client back to the old window: wait for it to exit first.
pub fn startup() {
    #[cfg(target_os = "macos")]
    if let Some(pid) = after(std::env::args_os().skip(1)) {
        wait_for_exit(pid);
    }
    let _ = running_file_id();
}

fn after(args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let mut args = args.into_iter();
    args.next().filter(|a| a == AFTER)?;
    args.next()?.to_str()?.parse().ok().filter(|pid| *pid > 0)
}

#[cfg(target_os = "macos")]
fn wait_for_exit(pid: i32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    // SAFETY: signal 0 sends nothing: it only asks whether the process is there.
    while unsafe { libc::kill(pid, 0) } == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// canonical, so that it compares equal to the canonical installed path
pub fn running_exe() -> Result<PathBuf, String> {
    std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find the running program: {e}"))
}

// read once at start: after an update the same path holds another file
pub fn running_file_id() -> Result<(u64, u64), String> {
    RUNNING.get_or_init(|| running_exe().and_then(|p| file_id(&p).map_err(|e| format!("cannot stat {}: {e}", p.display())))).clone()
}

pub fn installed_bin() -> Result<PathBuf, String> {
    Ok(home()?.join("Applications/Nier.app/Contents/MacOS/nier-client"))
}

// The window's place is the system's to give.
pub fn reopen(_window: &tauri::WebviewWindow) -> Result<Option<bool>, String> {
    Ok(None)
}

/// The application that holds the program `exe`.
fn bundle(exe: &Path) -> Option<&Path> {
    exe.ancestors().nth(3).filter(|app| app.extension().is_some_and(|e| e == "app"))
}

fn open_args(app: &Path, pid: u32, args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    if args.first().is_some_and(|a| a == AFTER) {
        args.drain(..args.len().min(2));
    }
    ["-n".into(), app.into(), "--args".into(), AFTER.into(), pid.to_string().into()].into_iter().chain(args).collect()
}

pub fn relaunch(exe: &Path, _window: &tauri::WebviewWindow) -> Result<(), String> {
    let app = bundle(exe).ok_or_else(|| format!("{} is not inside an application", exe.display()))?;
    // Through `open`, as the Finder would: the new client is then the application, with its icon and its name.
    let opened = std::process::Command::new("/usr/bin/open")
        .args(open_args(app, std::process::id(), std::env::args_os().skip(1)))
        .status()
        .map_err(|e| format!("cannot start {}: {e}", app.display()))?;
    if !opened.success() {
        return Err(format!("cannot start {}: open {opened}", app.display()));
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relaunch_opens_the_application_and_names_this_process_once() {
        let app = Path::new("/Users/a/Applications/Nier.app");
        assert_eq!(open_args(app, 7, ["--x".into()]), ["-n", "/Users/a/Applications/Nier.app", "--args", "--after", "7", "--x"]);
        assert_eq!(open_args(app, 8, ["--after".into(), "7".into(), "--x".into()]), ["-n", "/Users/a/Applications/Nier.app", "--args", "--after", "8", "--x"]);
    }

    #[test]
    fn the_process_to_wait_for_is_read_from_the_first_argument_only() {
        let read = |args: &[&str]| after(args.iter().map(OsString::from));
        assert_eq!(read(&["--after", "7", "--x"]), Some(7));
        for none in [&["--x", "--after", "7"][..], &["--after"], &["--after", "x"], &["--after", "0"], &["--after", "-1"], &[]] {
            assert_eq!(read(none), None, "{none:?}");
        }
    }

    #[test]
    fn the_application_is_three_folders_above_its_program() {
        let exe = Path::new("/Users/a/Applications/Nier.app/Contents/MacOS/nier-client");
        assert_eq!(bundle(exe), Some(Path::new("/Users/a/Applications/Nier.app")));
        assert_eq!(bundle(Path::new("/work/target/debug/nier-client")), None);
    }
}
