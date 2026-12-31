pub use crate::platform::shared::Proc;
use super::parse;
use std::ffi::OsString;
use std::io;
use std::mem::{MaybeUninit, size_of};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;

fn my_uid() -> libc::uid_t {
    unsafe { libc::getuid() }
}

/// Only for the plain C structures of `proc_info.h`, where all zeros is a value.
unsafe fn pid_info<T>(pid: u32, flavor: libc::c_int) -> io::Result<T> {
    let mut out = MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as libc::c_int;
    let written = unsafe { libc::proc_pidinfo(pid as libc::c_int, flavor, 0, out.as_mut_ptr().cast(), size) };
    if written != size {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { out.assume_init() })
}

fn bsd_info(pid: u32) -> io::Result<libc::proc_bsdinfo> {
    unsafe { pid_info(pid, libc::PROC_PIDTBSDINFO) }
}

fn all_pids() -> Vec<u32> {
    let mut room = unsafe { libc::proc_listallpids(null_mut(), 0) }.max(0) as usize + 64;
    loop {
        let mut pids: Vec<libc::pid_t> = vec![0; room];
        let bytes = (room * size_of::<libc::pid_t>()) as libc::c_int;
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) }.max(0) as usize;
        if count < room {
            pids.truncate(count);
            return pids.into_iter().filter_map(|p| u32::try_from(p).ok().filter(|p| *p > 0)).collect();
        }
        room *= 2;
    }
}

pub fn own_pids() -> Vec<u32> {
    let me = my_uid();
    all_pids().into_iter().filter(|pid| bsd_info(*pid).is_ok_and(|info| info.pbi_uid == me)).collect()
}

/// `None` above a process of this user means another user's process, where the walk up ends.
pub fn parent(pid: u32) -> io::Result<Option<u32>> {
    // The short form is the one the kernel also gives for another user's process.
    let info: libc::proc_bsdshortinfo = unsafe { pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO) }?;
    Ok((info.pbsi_uid == my_uid()).then_some(info.pbsi_ppid))
}

pub fn exe(pid: u32) -> io::Result<PathBuf> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let written = unsafe { libc::proc_pidpath(pid as libc::c_int, path.as_mut_ptr().cast(), path.len() as u32) };
    if written <= 0 {
        return Err(io::Error::last_os_error());
    }
    path.truncate(written as usize);
    Ok(OsString::from_vec(path).into())
}

pub fn comm(pid: u32) -> Option<String> {
    let named = exe(pid).ok().and_then(|path| parse::program_name(&path));
    named.or_else(|| {
        let short = bsd_info(pid).ok()?.pbi_comm;
        let bytes: Vec<u8> = short.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    })
}

fn cwd(pid: u32) -> io::Result<PathBuf> {
    let info: libc::proc_vnodepathinfo = unsafe { pid_info(pid, libc::PROC_PIDVNODEPATHINFO) }?;
    let bytes: Vec<u8> = info.pvi_cdir.vip_path.iter().flatten().map(|c| *c as u8).take_while(|b| *b != 0).collect();
    Ok(OsString::from_vec(bytes).into())
}

pub fn list_own() -> Vec<Proc> {
    own_pids()
        .into_iter()
        .filter_map(|pid| Some(Proc { pid, cwd: cwd(pid).ok()?, comm: comm(pid)? }))
        .collect()
}

/// When the process started, to tell it from another of the same number; none for a dead one.
pub fn born_at(pid: u32) -> Option<u64> {
    start_time(pid)
}

pub fn start_time(pid: u32) -> Option<u64> {
    let info = bsd_info(pid).ok().filter(|info| info.pbi_status != libc::SZOMB)?;
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

pub fn bytes_read() -> Option<u64> {
    let mut usage = MaybeUninit::<libc::rusage_info_v2>::zeroed();
    let done = unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast::<libc::rusage_info_t>()) };
    if done != 0 {
        return None;
    }
    let usage = unsafe { usage.assume_init() };
    Some(usage.ri_diskio_bytesread + usage.ri_diskio_byteswritten)
}

fn sysctl(mib: &mut [libc::c_int], out: *mut libc::c_void, size: &mut libc::size_t) -> io::Result<()> {
    let done = unsafe { libc::sysctl(mib.as_mut_ptr(), mib.len() as libc::c_uint, out, size, null_mut(), 0) };
    if done != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn args_env(pid: u32) -> io::Result<(Vec<String>, Vec<String>)> {
    let mut most: libc::c_int = 0;
    let mut size = size_of::<libc::c_int>();
    sysctl(&mut [libc::CTL_KERN, libc::KERN_ARGMAX], (&raw mut most).cast(), &mut size)?;
    let mut block = vec![0u8; most.max(0) as usize];
    let mut size = block.len();
    sysctl(&mut [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int], block.as_mut_ptr().cast(), &mut size)?;
    parse::procargs(&block[..size]).ok_or_else(|| io::Error::other(format!("the arguments of process {pid} are unreadable")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The child of the test below: a program of Apple would hide its environment.
    #[test]
    fn stand_in() {
        if std::env::var_os("NIER_STAND_IN").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }

    #[test]
    fn this_process_is_listed_with_its_folder() {
        let me = list_own().into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert_eq!(me.cwd, std::env::current_dir().unwrap().canonicalize().unwrap());
        assert!(bytes_read().is_some());
        println!("proved: 2 own process listed with its folder");
    }

    #[test]
    fn a_child_has_a_start_time_until_it_is_reaped() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        assert!(start_time(pid).is_some());
        assert_eq!(parent(pid).unwrap(), Some(std::process::id()));
        assert_eq!(comm(pid).as_deref(), Some("sleep"));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(start_time(pid), None);
        println!("proved: 2 child start time and parent read, none once reaped");
    }

    #[test]
    fn the_arguments_and_environment_of_a_child_are_read() {
        let this = std::env::current_exe().unwrap();
        let name = format!("{}::stand_in", module_path!().split_once("::").unwrap().1);
        let child = Running(Command::new(this).args(["--exact", &name]).env("NIER_STAND_IN", "1").stdout(Stdio::null()).spawn().unwrap());
        let (args, env) = args_env(child.0.id()).unwrap();
        assert!(args.contains(&name), "{args:?}");
        assert!(env.iter().any(|v| v == "NIER_STAND_IN=1"));
        println!("proved: 2 child arguments and environment read");
    }

    #[test]
    fn a_process_of_root_is_above_and_has_no_parent_for_nier() {
        assert_eq!(parent(1).unwrap(), None);
        println!("proved: 2 parent of a process of root is answered");
    }
}
