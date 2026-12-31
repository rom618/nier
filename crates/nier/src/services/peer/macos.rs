use super::{MAX_HOPS, Verdict, above, is_ours};
use crate::engine::claude_code::tmux;
use std::cell::OnceCell;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

trait MacProcs {
    fn own_pids(&self) -> Vec<u32>;
    /// The local and foreign address of each TCP socket of a process; nothing for one that has ended.
    fn connections(&self, pid: u32) -> io::Result<Vec<(SocketAddr, SocketAddr)>>;
    /// `None` for another user's process.
    fn parent(&self, pid: u32) -> io::Result<Option<u32>>;
    fn exe(&self, pid: u32) -> io::Result<PathBuf>;
    fn args(&self, pid: u32) -> io::Result<Vec<String>>;
    fn comm(&self, pid: u32) -> String;
    /// `None` also where the system hides the environment, as it does for Apple's own programs.
    fn variable(&self, pid: u32, name: &str) -> Option<String>;
}

/// `vflag` 1 is IPv4, whose address ends the 16 bytes; the port is in network order.
fn address(vflag: u8, ip: [u8; 16], port: i32) -> SocketAddr {
    let ip = if vflag & 1 != 0 { IpAddr::V4(Ipv4Addr::new(ip[12], ip[13], ip[14], ip[15])) } else { IpAddr::V6(Ipv6Addr::from(ip)) };
    SocketAddr::new(ip.to_canonical(), u16::from_be(port as u16))
}

fn canonical(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

fn is_nier_tmux(procs: &dyn MacProcs, pid: u32) -> io::Result<bool> {
    // Another user's process is not Nier's tmux server, and its arguments are closed.
    if procs.parent(pid)?.is_none() || procs.exe(pid)?.file_name().is_none_or(|name| name != "tmux") {
        return Ok(false);
    }
    Ok(procs.args(pid)?.windows(2).any(|w| w[0] == "-L" && w[1] == tmux::SERVER))
}

/// The outermost one below Nier's tmux: what Nier gave the session, which what runs inside cannot change.
fn session_variable(procs: &dyn MacProcs, pid: u32, name: &str) -> Option<String> {
    let mut found = None;
    let mut at = Some(pid);
    for _ in 0..MAX_HOPS {
        let Some(pid) = at.filter(|p| *p > 1) else { break };
        if is_nier_tmux(procs, pid).unwrap_or(false) {
            break;
        }
        found = procs.variable(pid, name).or(found);
        at = procs.parent(pid).ok().flatten();
    }
    found
}

fn judge(procs: &dyn MacProcs, remote: SocketAddr, local: SocketAddr) -> Verdict {
    let (remote, local) = (canonical(remote), canonical(local));
    let mut pids = procs.own_pids();
    if pids.is_empty() {
        return Verdict::Unknown("the process list is unreadable".into());
    }
    pids.sort_by_key(|pid| std::cmp::Reverse(*pid));
    let mut unread = None;
    let peer = pids.into_iter().find(|pid| match procs.connections(*pid) {
        Ok(open) => open.iter().any(|(at, to)| canonical(*at) == remote && canonical(*to) == local),
        Err(e) => {
            unread.get_or_insert_with(|| format!("the sockets of process {pid} are unreadable: {e}"));
            false
        }
    });
    let Some(peer) = peer else {
        let ours = remote.ip().is_loopback() || is_ours(remote.ip());
        return match unread {
            Some(reason) => Verdict::Unknown(reason),
            None if ours => Verdict::Unknown(format!("no process of this user holds a socket of {remote}")),
            None => Verdict::Remote,
        };
    };
    let failed = OnceCell::new();
    let note = |pid: u32, e: io::Error| {
        failed.get_or_init(|| format!("process {pid} is unreadable: {e}"));
    };
    let verdict = above(
        peer,
        &|pid| procs.parent(pid).unwrap_or_else(|e| { note(pid, e); None }),
        &|pid| is_nier_tmux(procs, pid).unwrap_or_else(|e| { note(pid, e); false }),
        &|pid| procs.comm(pid),
    );
    match failed.into_inner() {
        Some(reason) if verdict == Verdict::NotAgent => Verdict::Unknown(reason),
        _ => verdict,
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{MacProcs, address, judge, session_variable};
    use crate::platform::proc;
    use crate::services::peer::{PeerJudge, ProcPeer, SessionEnv, Verdict};
    use libproc::libproc::net_info::{SocketFDInfo, SocketInfoKind};
    use std::io;
    use std::mem::size_of;
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::ptr::null_mut;

    /// `PROC_PIDFDSOCKETINFO` of `sys/proc_info.h`, which `libc` does not declare.
    const SOCKET_INFO: libc::c_int = 3;

    fn gone(e: &io::Error) -> bool {
        matches!(e.raw_os_error(), Some(libc::ESRCH | libc::EBADF))
    }

    /// The result of a `libproc` call that answers 0 on failure, and sets `errno` only then.
    fn answer(call: impl FnOnce() -> libc::c_int) -> io::Result<usize> {
        unsafe { *libc::__error() = 0 };
        let n = call();
        let e = io::Error::last_os_error();
        if n <= 0 && e.raw_os_error() != Some(0) {
            return Err(e);
        }
        Ok(n.max(0) as usize)
    }

    fn descriptors(pid: libc::c_int) -> io::Result<Vec<libc::proc_fdinfo>> {
        let one = size_of::<libc::proc_fdinfo>();
        let mut room = answer(|| unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, null_mut(), 0) })? / one + 32;
        loop {
            let mut fds: Vec<libc::proc_fdinfo> = (0..room).map(|_| libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }).collect();
            let bytes = (room * one) as libc::c_int;
            let count = answer(|| unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) })? / one;
            if count < room {
                fds.truncate(count);
                return Ok(fds);
            }
            room *= 2;
        }
    }

    fn connection(pid: libc::c_int, fd: i32) -> io::Result<Option<(SocketAddr, SocketAddr)>> {
        let mut info = SocketFDInfo::default();
        let size = size_of::<SocketFDInfo>();
        let written = answer(|| unsafe { libc::proc_pidfdinfo(pid, fd, SOCKET_INFO, (&raw mut info).cast(), size as libc::c_int) })?;
        if written != size {
            return Err(io::Error::other(format!("{written} bytes of socket information instead of {size}")));
        }
        if !matches!(SocketInfoKind::from(info.psi.soi_kind), SocketInfoKind::Tcp) {
            return Ok(None);
        }
        // The kernel filled the TCP member, as `soi_kind` says, and both address forms are plain bytes.
        let (tcp, local, foreign) = unsafe {
            let tcp = info.psi.soi_proto.pri_tcp.tcpsi_ini;
            (tcp, tcp.insi_laddr.ina_6.s6_addr, tcp.insi_faddr.ina_6.s6_addr)
        };
        Ok(Some((address(tcp.insi_vflag, local, tcp.insi_lport), address(tcp.insi_vflag, foreign, tcp.insi_fport))))
    }

    impl MacProcs for ProcPeer {
        fn own_pids(&self) -> Vec<u32> {
            proc::own_pids()
        }

        fn connections(&self, pid: u32) -> io::Result<Vec<(SocketAddr, SocketAddr)>> {
            let pid = pid as libc::c_int;
            let fds = match descriptors(pid) {
                Err(e) if gone(&e) => return Ok(Vec::new()),
                fds => fds?,
            };
            let mut open = Vec::new();
            for fd in fds.iter().filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32) {
                match connection(pid, fd.proc_fd) {
                    Err(e) if gone(&e) => {}
                    one => open.extend(one?),
                }
            }
            Ok(open)
        }

        fn parent(&self, pid: u32) -> io::Result<Option<u32>> {
            proc::parent(pid)
        }

        fn exe(&self, pid: u32) -> io::Result<PathBuf> {
            proc::exe(pid)
        }

        fn args(&self, pid: u32) -> io::Result<Vec<String>> {
            Ok(proc::args_env(pid)?.0)
        }

        fn comm(&self, pid: u32) -> String {
            proc::comm(pid).unwrap_or_default()
        }

        fn variable(&self, pid: u32, name: &str) -> Option<String> {
            let (_, env) = proc::args_env(pid).ok()?;
            env.iter().find_map(|entry| entry.strip_prefix(name)?.strip_prefix('=').map(str::to_string))
        }
    }

    impl SessionEnv for ProcPeer {
        fn worker_token(&self, pid: u32) -> Option<String> {
            session_variable(self, pid, "NIER_WORKER_TOKEN")
        }
    }

    impl PeerJudge for ProcPeer {
        fn judge(&self, remote: SocketAddr, local: SocketAddr) -> Verdict {
            judge(self, remote, local)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::process::{Command, Stdio};

        /// The child of the test below: a program of Apple would hide its environment.
        #[test]
        fn stand_in() {
            if std::env::var_os("NIER_STAND_IN").is_some() {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }

        #[test]
        fn the_token_of_a_session_is_read_from_a_real_process() {
            let name = format!("{}::stand_in", module_path!().split_once("::").unwrap().1);
            let this = std::env::current_exe().unwrap();
            let mut child = Command::new(this).args(["--exact", &name]).env("NIER_STAND_IN", "1").env("NIER_WORKER_TOKEN", "made-up").stdout(Stdio::null()).spawn().unwrap();
            let read = ProcPeer.worker_token(child.id());
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(read.as_deref(), Some("made-up"));
            println!("proved: 2 session token of a child read");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[derive(Default)]
    struct Fake {
        pids: Vec<u32>,
        open: HashMap<u32, (SocketAddr, SocketAddr)>,
        parent: HashMap<u32, u32>,
        exe: HashMap<u32, &'static str>,
        args: HashMap<u32, Vec<&'static str>>,
        token: HashMap<u32, &'static str>,
        unread: HashSet<(&'static str, u32)>,
    }

    impl Fake {
        fn read<T>(&self, what: &'static str, pid: u32, value: T) -> io::Result<T> {
            if self.unread.contains(&(what, pid)) { Err(io::Error::other("refused")) } else { Ok(value) }
        }
    }

    impl MacProcs for Fake {
        fn own_pids(&self) -> Vec<u32> {
            self.pids.clone()
        }
        fn connections(&self, pid: u32) -> io::Result<Vec<(SocketAddr, SocketAddr)>> {
            self.read("sockets", pid, self.open.get(&pid).copied().into_iter().collect())
        }
        /// A process without an entry belongs to another user.
        fn parent(&self, pid: u32) -> io::Result<Option<u32>> {
            self.read("parent", pid, self.parent.get(&pid).copied())
        }
        fn exe(&self, pid: u32) -> io::Result<PathBuf> {
            self.read("exe", pid, self.exe.get(&pid).map(PathBuf::from).unwrap_or_default())
        }
        fn args(&self, pid: u32) -> io::Result<Vec<String>> {
            self.read("args", pid, self.args.get(&pid).into_iter().flatten().map(|a| a.to_string()).collect())
        }
        fn comm(&self, pid: u32) -> String {
            self.exe.get(&pid).and_then(|p| p.rsplit('/').next()).unwrap_or_default().to_string()
        }
        fn variable(&self, pid: u32, _: &str) -> Option<String> {
            self.token.get(&pid).map(|t| t.to_string())
        }
    }

    fn at(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn addrs() -> (SocketAddr, SocketAddr) {
        (at("127.0.0.1:50000"), at("127.0.0.1:7340"))
    }

    /// curl 10 under a shell, claude and the tmux server, which launchd (pid 1) started.
    fn chain(server: &[&'static str]) -> Fake {
        let mut f = Fake { pids: vec![10, 20, 30, 40], ..Fake::default() };
        for (pid, parent, exe) in [(10, 20, "/usr/bin/curl"), (20, 30, "/bin/zsh"), (30, 40, "/x/claude"), (40, 1, "/opt/homebrew/bin/tmux")] {
            f.parent.insert(pid, parent);
            f.exe.insert(pid, exe);
        }
        f.args.insert(40, server.to_vec());
        f.open.insert(10, addrs());
        f
    }

    fn verdict(f: &Fake) -> Verdict {
        judge(f, addrs().0, addrs().1)
    }

    const NIER: [&str; 4] = ["tmux", "-L", "nier", "new-session"];

    #[test]
    fn a_process_under_nier_tmux_is_an_agent_and_under_another_server_is_not() {
        assert_eq!(verdict(&chain(&NIER)), Verdict::Agent { pid: 10, pane_comm: "claude".into() });
        assert_eq!(verdict(&chain(&["tmux", "new"])), Verdict::NotAgent);
        assert_eq!(verdict(&chain(&["tmux", "-L", "other"])), Verdict::NotAgent);
    }

    #[test]
    fn a_session_is_told_by_what_nier_gave_it_not_by_what_runs_inside() {
        let mut f = chain(&NIER);
        f.token.extend([(10, "overridden"), (30, "given"), (40, "servers")]);
        assert_eq!(session_variable(&f, 10, "NIER_WORKER_TOKEN").as_deref(), Some("given"));
        f.token.remove(&30);
        assert_eq!(session_variable(&f, 10, "NIER_WORKER_TOKEN").as_deref(), Some("overridden"));
    }

    #[test]
    fn a_mapped_address_is_the_same_connection() {
        let mut f = chain(&NIER);
        f.open.insert(10, (at("[::ffff:127.0.0.1]:50000"), at("[::ffff:127.0.0.1]:7340")));
        assert!(matches!(verdict(&f), Verdict::Agent { .. }));
    }

    #[test]
    fn a_socket_nobody_holds_is_unknown_for_this_machine_and_remote_otherwise() {
        let f = Fake { pids: vec![10], ..Fake::default() };
        assert!(matches!(verdict(&f), Verdict::Unknown(_)));
        assert_eq!(judge(&f, at("192.0.2.9:40000"), at("192.0.2.1:7340")), Verdict::Remote);
        assert!(matches!(judge(&Fake::default(), at("192.0.2.9:40000"), at("192.0.2.1:7340")), Verdict::Unknown(_)));
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for unread in [("sockets", 10), ("parent", 10), ("parent", 20), ("parent", 30), ("parent", 40), ("exe", 40), ("args", 40)] {
            let mut f = chain(&NIER);
            f.unread.insert(unread);
            assert!(matches!(verdict(&f), Verdict::Unknown(_)), "{unread:?}");
        }
        let mut far = Fake { pids: vec![10], ..Fake::default() };
        far.unread.insert(("sockets", 10));
        assert!(matches!(judge(&far, at("192.0.2.9:40000"), at("192.0.2.1:7340")), Verdict::Unknown(_)));
    }

    #[test]
    fn an_unreadable_process_that_holds_something_else_does_not_hide_the_holder() {
        let mut f = chain(&NIER);
        f.unread.insert(("sockets", 40));
        assert!(matches!(verdict(&f), Verdict::Agent { .. }));
    }

    #[test]
    fn the_walk_ends_at_another_users_process_without_reading_it() {
        let mut f = chain(&NIER);
        f.parent.remove(&30);
        f.unread.insert(("exe", 30));
        assert_eq!(verdict(&f), Verdict::NotAgent);
    }

    #[test]
    fn a_parent_loop_stops() {
        let mut f = chain(&["tmux"]);
        f.parent.insert(40, 10);
        assert_eq!(verdict(&f), Verdict::NotAgent);
    }

    #[test]
    fn addresses_are_read_from_the_kernels_bytes() {
        let port = i32::from(50000u16.to_be());
        let mut v4 = [0u8; 16];
        v4[12..].copy_from_slice(&[127, 0, 0, 1]);
        assert_eq!(address(1, v4, port), at("127.0.0.1:50000"));
        let mut v6 = [0u8; 16];
        v6[15] = 1;
        assert_eq!(address(2, v6, port), at("[::1]:50000"));
        let mut mapped = v4;
        mapped[10..12].copy_from_slice(&[0xff, 0xff]);
        assert_eq!(address(2, mapped, port), at("127.0.0.1:50000"));
    }
}
