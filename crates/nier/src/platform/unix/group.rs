//! The processes a command starts, killed together.

use std::io;
use tokio::process::{Child, Command};

pub fn lead(command: &mut Command) {
    command.process_group(0);
}

/// What tells this command's group from a later one of the same number.
pub fn born(child: &Child) -> Option<(u32, u64)> {
    let pid = child.id()?;
    Some((pid, crate::platform::proc::born_at(pid)?))
}

/// Kills the group a stopped Nier left, if its first process is still the one that was noted.
pub fn stop_left(pid: u32, born: u64) {
    if crate::platform::proc::born_at(pid) == Some(born) {
        drop(Group(rustix::process::Pid::from_raw(pid as i32)));
    }
}

/// Dropped before the command ended, it kills the command and every process it started.
pub struct Group(Option<rustix::process::Pid>);

impl Group {
    pub fn of(child: &Child) -> io::Result<Self> {
        Ok(Self(child.id().and_then(|id| rustix::process::Pid::from_raw(id as i32))))
    }

    pub fn ended(mut self) {
        self.0 = None;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let Some(pid) = self.0 else { return };
        if let Err(e) = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL)
            && e != rustix::io::Errno::SRCH
        {
            tracing::warn!(error = %e, "a command and its helpers were not stopped");
        }
    }
}
