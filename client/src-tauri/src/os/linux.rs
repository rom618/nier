pub use super::unix::{config_dir, file_id, home, state_dir};
use std::path::{Path, PathBuf};

const DELETED_SUFFIX: &str = " (deleted)";

pub fn startup() {}

pub fn running_exe() -> Result<PathBuf, String> {
    let link = std::fs::read_link("/proc/self/exe").map_err(|e| format!("/proc/self/exe: {e}"))?;
    let text = link.to_string_lossy();
    Ok(PathBuf::from(text.strip_suffix(DELETED_SUFFIX).unwrap_or(&text)))
}

pub fn running_file_id() -> Result<(u64, u64), String> {
    file_id(Path::new("/proc/self/exe")).map_err(|e| format!("/proc/self/exe: {e}"))
}

pub fn installed_bin() -> Result<PathBuf, String> {
    Ok(home()?.join(".local/bin/nier-client"))
}

// The window's place is the compositor's to give.
pub fn reopen(_window: &tauri::WebviewWindow) -> Result<Option<bool>, String> {
    Ok(None)
}

pub fn relaunch(exe: &Path, _window: &tauri::WebviewWindow) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    Err(format!("cannot start {}: {err}", exe.display()))
}
