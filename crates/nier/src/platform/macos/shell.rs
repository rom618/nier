pub use crate::platform::shared::ScriptRun;
use std::io;
use std::path::Path;
use std::process::Command;
use tokio::process::Child;

pub const DISMISSED_CODE: i64 = 126;
pub const DISMISSED_LINE: &str = "The administrator window was closed: nothing ran";

fn not_built() -> io::Error {
    io::Error::other("not built yet on macOS")
}

pub fn tar() -> Command {
    Command::new("tar")
}

pub fn open_file(_p: &Path) -> io::Result<()> {
    Err(not_built())
}

pub fn display_available() -> bool {
    false
}

pub fn elevation_available() -> bool {
    false
}

pub fn script(_run: &ScriptRun<'_>) -> io::Result<Child> {
    Err(not_built())
}
