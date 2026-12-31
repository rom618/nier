pub use crate::platform::shared::Usage;
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus};

/// No group yet: the command runs, uncounted.
pub struct Group;

impl Group {
    pub fn enter(_id: &str) -> Group {
        Group
    }

    pub fn why(&self) -> Option<&str> {
        Some("not built yet on macOS")
    }

    pub fn hold(&self) {}

    pub fn spawn(&mut self, make: &dyn Fn() -> Command) -> io::Result<Child> {
        make().spawn()
    }

    pub fn wait(&mut self, mut child: Child, _refused: &dyn Fn(io::Error)) -> io::Result<ExitStatus> {
        child.wait()
    }

    pub fn sample(&mut self) {}

    pub fn usage(&mut self) -> Usage {
        Usage::default()
    }

    pub fn left(&self) -> u32 {
        0
    }

    pub fn release(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn direct(command: &mut std::process::Command) -> io::Result<i32> {
    Err(command.exec())
}

pub fn code(status: ExitStatus) -> i32 {
    status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(1)
}

pub fn end(status: ExitStatus) -> i32 {
    code(status)
}
