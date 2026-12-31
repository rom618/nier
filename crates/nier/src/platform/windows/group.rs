//! The processes a command starts, killed together.

use super::handle;
use super::term::job::Job;
use std::io;
use tokio::process::{Child, Command};
use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

pub fn lead(_command: &mut Command) {}

/// Nothing to note or stop: the job closes when Nier ends, and takes all that is in it.
pub fn born(_child: &Child) -> Option<(u32, u64)> {
    None
}

pub fn stop_left(_pid: u32, _born: u64) {}

/// Dropped, it kills every process still in the job.
pub struct Group {
    _job: Job,
}

impl Group {
    pub fn of(child: &Child) -> io::Result<Self> {
        let job = Job::new()?;
        let process = child.raw_handle().ok_or_else(|| io::Error::other("the command already ended"))?;
        // SAFETY: both handles are open.
        handle::check(unsafe { AssignProcessToJobObject(job.raw(), process.cast()) })?;
        Ok(Self { _job: job })
    }

    pub fn ended(self) {}
}
