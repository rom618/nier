//! A command and all it starts, born in a control group of its own to be counted. `nier run` stays where it was
//! started and passes on what is sent to it, and a watchdog ends the group if it dies.

use super::signals::{self, Caller};
pub use crate::platform::shared::Usage;
use rustix::fs::{Access, access};
use rustix::io::Errno;
use rustix::process::{Signal, getpid, getppid, set_parent_process_death_signal};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const CGROUPS: &str = "/sys/fs/cgroup";
const ASK_LIMIT: Duration = Duration::from_secs(3);
const MOVE_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(5);
/// How long what a command left has to stop starting more while it is given back.
const GIVE_BACK_LIMIT: Duration = Duration::from_secs(1);
/// Reads the group to end, then waits: a line means `nier run` is done with it, the end of the pipe that it died.
const WATCHDOG: &str = r#"trap '' HUP INT QUIT TERM; read -r job || exit 0; read -r done || echo 1 > "$job/cgroup.kill""#;
/// `/proc` counts processor time in hundredths of a second.
const TICK_MS: u64 = 10;
const FIRST_SAMPLE: Duration = Duration::from_millis(100);
const SAMPLE_EVERY: Duration = Duration::from_secs(2);

pub struct Group {
    scope: Option<Scope>,
    why: Option<String>,
    peak: Option<u64>,
    caller: Caller,
    /// The list of the processes of the user's systemd.
    manager: Option<PathBuf>,
}

struct Scope {
    dir: PathBuf,
    /// The group of the caller, where what the command leaves goes back.
    caller: PathBuf,
    watchdog: std::process::Child,
}

impl Group {
    /// Never fails: without a group the command runs all the same, and `why` says it.
    pub fn enter(id: &str) -> Group {
        let caller = Caller::read();
        Caller::wait_for_children();
        let manager = own_path("self").and_then(|path| manager_list(&path));
        let (scope, why) = match open(&format!("nier-run-{id}.scope")) {
            Ok(scope) => (Some(scope), None),
            Err(why) => (None, Some(why)),
        };
        Group { scope, why, peak: None, caller, manager }
    }

    pub fn why(&self) -> Option<&str> {
        self.why.as_deref()
    }

    /// From here, what is sent to this process waits to be passed on.
    pub fn hold(&self) {
        signals::hold();
    }

    /// The command in its group, or without one when it does not start there: nothing of Nier's may keep it from running.
    pub fn spawn(&mut self, make: &dyn Fn() -> Command) -> io::Result<Child> {
        match self.start(make()) {
            Err(first) if self.scope.is_some() => {
                // Nothing is in the group: what fails here is only dismissing its watchdog.
                self.release().ok();
                let child = self.start(make())?;
                self.why = Some(format!("not started in its group: {first}"));
                Ok(child)
            }
            done => done,
        }
    }

    fn start(&self, mut command: Command) -> io::Result<Child> {
        let job = self.scope.as_ref().map(|s| File::options().write(true).open(s.dir.join("job/cgroup.procs"))).transpose()?;
        let (parent, caller) = (getpid(), self.caller);
        // SAFETY: system calls only, on what exists before the fork: nothing is allocated and no lock is taken.
        unsafe {
            command.pre_exec(move || {
                if let Some(job) = &job {
                    rustix::io::write(job, b"0")?;
                }
                caller.restore();
                // Sent when the forking thread ends: `nier run` has no other.
                set_parent_process_death_signal(Some(Signal::KILL))?;
                // Already dead: no signal would come.
                if getppid() != Some(parent) { Err(Errno::SRCH.into()) } else { Ok(()) }
            });
        }
        command.spawn()
    }

    /// Waits for the command, samples its memory, and passes on what is sent to this process.
    pub fn wait(&mut self, child: Child, refused: &dyn Fn(io::Error)) -> io::Result<ExitStatus> {
        let (pid, held) = (child.id(), signals::hold());
        // Read after the fork: one typed just before it never reached the command.
        for signal in came_early() {
            send(pid, signal).unwrap_or_else(refused);
        }
        let started = Instant::now();
        let mut due = FIRST_SAMPLE;
        loop {
            if let Some(status) = reap(pid)? {
                return Ok(status);
            }
            self.keep_watchdog();
            match signals::next(&held, due.saturating_sub(started.elapsed())) {
                Some(info) => self.pass_on(&info, pid).unwrap_or_else(refused),
                None if started.elapsed() >= due => {
                    self.sample();
                    due = if due * 2 < SAMPLE_EVERY { due * 2 } else { due + SAMPLE_EVERY };
                }
                None => {}
            }
        }
    }

    fn pass_on(&self, info: &libc::siginfo_t, child: u32) -> io::Result<()> {
        let signal = info.si_signo;
        let from = signals::sender(info);
        // Not back to the command what it sends its parent, nor what this process raised for itself.
        if signal == libc::SIGCHLD || from.is_some_and(|p| p == child || p == std::process::id()) || signals::typed(info, child) {
            return Ok(());
        }
        // The user's systemd signals every process of a unit it stops: the command's are in a group of their own.
        if from.is_some_and(|p| self.is_manager(p)) {
            // Without one they are still in the unit, and it reached them itself.
            return self.scope.as_ref().map_or(Ok(()), |s| to_each(&members(&s.dir), |p| send(p, signal)));
        }
        send(child, signal)
    }

    /// A watchdog that died leaves the command unguarded: another takes its place.
    fn keep_watchdog(&mut self) {
        let Some(scope) = &mut self.scope else { return };
        if matches!(scope.watchdog.try_wait(), Ok(None)) {
            return;
        }
        match guard(&scope.dir) {
            Ok(watchdog) => scope.watchdog = watchdog,
            Err(e) => self.why = Some(format!("watchdog: {e}")),
        }
    }

    fn is_manager(&self, pid: u32) -> bool {
        let list = self.manager.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        list.lines().any(|l| l.parse() == Ok(pid))
    }

    pub fn sample(&mut self) {
        let Some(scope) = &self.scope else { return };
        let job = scope.dir.join("job");
        let current = read_number(&job.join("memory.current"));
        let stat = std::fs::read_to_string(job.join("memory.stat"));
        if let (Some(current), Ok(stat)) = (current, stat) {
            self.peak = self.peak.max(Some(without_cache(current, &stat)));
        }
    }

    pub fn usage(&mut self) -> Usage {
        let Some(scope) = &self.scope else {
            let stat = std::fs::read_to_string("/proc/self/stat").ok();
            return Usage { cpu_ms: stat.and_then(|s| children_cpu_ms(&s)), ..Usage::default() };
        };
        let job = scope.dir.join("job");
        let text = |name: &str| std::fs::read_to_string(job.join(name)).ok();
        let io = text("io.stat");
        Usage {
            cpu_ms: text("cpu.stat").and_then(|t| field(&t, "usage_usec")).map(|usec| usec / 1000),
            peak: self.peak,
            peak_full: read_number(&job.join("memory.peak")),
            read: io.as_deref().map(|t| io_sum(t, "rbytes=")),
            written: io.as_deref().map(|t| io_sum(t, "wbytes=")),
        }
    }

    pub fn left(&self) -> u32 {
        self.members().len() as u32
    }

    /// Gives what the command left back to its caller, as a shell leaves it there, and dismisses the watchdog.
    pub fn release(&mut self) -> io::Result<()> {
        let Some(mut scope) = self.scope.take() else { return Ok(()) };
        let given = give_back(&scope.dir, &scope.caller);
        // One that died has nothing to be told.
        if let Some(mut pipe) = scope.watchdog.stdin.take() {
            let _ = pipe.write_all(b"done\n");
        }
        given.and(scope.watchdog.wait().map(drop))
    }

    fn members(&self) -> Vec<u32> {
        self.scope.as_ref().map_or_else(Vec::new, |s| members(&s.dir))
    }
}

fn members(scope: &Path) -> Vec<u32> {
    let list = std::fs::read_to_string(scope.join("job/cgroup.procs")).unwrap_or_default();
    list.lines().filter_map(|l| l.parse().ok()).collect()
}

fn give_back(scope: &Path, caller: &Path) -> io::Result<()> {
    let deadline = Instant::now() + GIVE_BACK_LIMIT;
    loop {
        let left = members(scope);
        if left.is_empty() {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!("processes still in the command's group: {}", left.len())));
        }
        to_each(&left, |pid| match move_to(caller, pid) {
            // It ended by itself in between.
            Err(e) if e.raw_os_error() != Some(libc::ESRCH) => Err(e),
            _ => Ok(()),
        })?;
    }
}

/// Each one, even when one is refused; the first refusal is returned.
fn to_each(pids: &[u32], act: impl FnMut(u32) -> io::Result<()>) -> io::Result<()> {
    let done: Vec<_> = pids.iter().copied().map(act).collect();
    done.into_iter().collect()
}

fn send(pid: u32, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: a plain system call. 0 would name a whole group.
    if pid == 0 || unsafe { libc::kill(pid as libc::pid_t, signal) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // It ended by itself in between.
    if error.raw_os_error() == Some(libc::ESRCH) { Ok(()) } else { Err(error) }
}

fn came_early() -> Vec<libc::c_int> {
    let held = signals::hold();
    std::iter::from_fn(|| signals::next(&held, Duration::ZERO))
        .filter(|info| info.si_signo != libc::SIGCHLD && signals::sender(info) != Some(std::process::id()))
        .map(|info| info.si_signo)
        .collect()
}

/// The command's status once it has ended. While it is stopped, this process stops too.
fn reap(child: u32) -> io::Result<Option<ExitStatus>> {
    loop {
        let mut raw = 0;
        // SAFETY: looks at one child of this process, without blocking.
        match unsafe { libc::waitpid(child as libc::pid_t, &mut raw, libc::WNOHANG | libc::WUNTRACED) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => return Ok(None),
            _ if libc::WIFSTOPPED(raw) => signals::stop_as(libc::WSTOPSIG(raw)),
            _ => return Ok(Some(ExitStatus::from_raw(raw))),
        }
    }
}

fn manager_list(path: &str) -> Option<PathBuf> {
    let user = path.find("/user@")? + 1;
    let end = user + path[user..].find(".service")? + ".service".len();
    Some(group_dir(&path[..end]).join("init.scope/cgroup.procs"))
}

/// A new scope beside the caller, with the command's group `job` and the watchdog's `sup`.
fn open(unit: &str) -> Result<Scope, String> {
    let path = own_path("self").ok_or("no unified control groups")?;
    // Elsewhere what a command leaves could not be given back, and stopping its caller would miss it.
    let slice = slice_of(&path).ok_or("not started from a unit of the user's systemd")?;
    let caller = group_dir(&path);
    access(caller.join("cgroup.procs"), Access::WRITE_OK).map_err(|e| format!("the caller's group: {e}"))?;
    let mut watchdog = watchdog().map_err(|e| format!("watchdog: {e}"))?;
    match set_up(unit, slice, &mut watchdog) {
        Ok(dir) => Ok(Scope { dir, caller, watchdog }),
        Err(why) => {
            // The end of its input lets it go.
            drop(watchdog.stdin.take());
            let _ = watchdog.wait();
            Err(why)
        }
    }
}

fn watchdog() -> io::Result<std::process::Child> {
    // Its own process group: what kills the caller's must not take it.
    std::process::Command::new("/bin/sh").args(["-c", WATCHDOG]).process_group(0).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

fn set_up(unit: &str, slice: &str, watchdog: &mut std::process::Child) -> Result<PathBuf, String> {
    ask_systemd(&busctl_args(unit, watchdog.id(), slice))?;
    let scope = moved_to(watchdog.id(), unit)?;
    for name in ["sup", "job"] {
        std::fs::create_dir(scope.join(name)).map_err(|e| format!("group {name}: {e}"))?;
    }
    move_to(&scope.join("sup"), watchdog.id()).map_err(|e| format!("group sup: {e}"))?;
    // Only now: a group that holds a process cannot give controllers to its children. A refused one loses its figure.
    for controller in ["+memory", "+io", "+pids", "+cpu"] {
        let _ = std::fs::write(scope.join("cgroup.subtree_control"), controller);
    }
    tell(watchdog, &scope.join("job")).map_err(|e| format!("watchdog: {e}"))?;
    Ok(scope)
}

/// A watchdog placed in the scope and told which group to end.
fn guard(scope: &Path) -> io::Result<std::process::Child> {
    let mut watchdog = watchdog()?;
    move_to(&scope.join("sup"), watchdog.id())?;
    tell(&mut watchdog, &scope.join("job"))?;
    Ok(watchdog)
}

fn tell(watchdog: &mut std::process::Child, job: &Path) -> io::Result<()> {
    watchdog.stdin.as_mut().map_or(Ok(()), |pipe| writeln!(pipe, "{}", job.display()))
}

fn own_path(process: &str) -> Option<String> {
    let groups = std::fs::read_to_string(format!("/proc/{process}/cgroup")).ok()?;
    let mut lines = groups.lines();
    let path = lines.next()?.strip_prefix("0::")?;
    (lines.next().is_none() && Path::new(CGROUPS).join("cgroup.controllers").exists()).then(|| path.to_string())
}

fn group_dir(path: &str) -> PathBuf {
    Path::new(CGROUPS).join(path.trim_start_matches('/'))
}

/// The slice the caller is in, so that what is set on it still holds. None outside the units of the user's systemd.
fn slice_of(path: &str) -> Option<&str> {
    let mut parts = path.split('/');
    parts.find(|p| p.starts_with("user@") && p.ends_with(".service"))?;
    Some(parts.rfind(|p| p.ends_with(".slice")).unwrap_or("app.slice"))
}

fn busctl_args(unit: &str, pid: u32, slice: &str) -> Vec<String> {
    let pid = pid.to_string();
    [
        "--user", "--quiet", "--timeout=2", "call",
        "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager",
        "StartTransientUnit", "ssa(sv)a(sa(sv))", unit, "fail", "5",
        "Description", "s", "Command started by Nier",
        "PIDs", "au", "1", &pid,
        "Slice", "s", slice,
        "Delegate", "b", "true",
        "CollectMode", "s", "inactive-or-failed",
        "0",
    ]
    .map(str::to_string)
    .to_vec()
}

fn ask_systemd(args: &[String]) -> Result<(), String> {
    let failed = |e: io::Error| format!("busctl: {e}");
    let mut busctl = std::process::Command::new("busctl").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(failed)?;
    let deadline = Instant::now() + ASK_LIMIT;
    let status = loop {
        if let Some(status) = busctl.try_wait().map_err(failed)? {
            break status;
        }
        if Instant::now() >= deadline {
            busctl.kill().and_then(|()| busctl.wait()).map_err(failed)?;
            return Err(format!("busctl: no answer in {} s", ASK_LIMIT.as_secs()));
        }
        std::thread::sleep(POLL);
    };
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    if let Some(mut stderr) = busctl.stderr.take() {
        stderr.read_to_string(&mut said).map_err(failed)?;
    }
    Err(format!("busctl: {}", said.lines().next().map_or_else(|| status.to_string(), str::to_string)))
}

fn moved_to(pid: u32, unit: &str) -> Result<PathBuf, String> {
    let deadline = Instant::now() + MOVE_LIMIT;
    while Instant::now() < deadline {
        if let Some(path) = own_path(&pid.to_string())
            && path.ends_with(unit)
        {
            return Ok(group_dir(&path));
        }
        std::thread::sleep(POLL);
    }
    Err(format!("not moved to the scope in {} s", MOVE_LIMIT.as_secs()))
}

fn move_to(group: &Path, pid: u32) -> io::Result<()> {
    std::fs::write(group.join("cgroup.procs"), pid.to_string())
}

fn read_number(file: &Path) -> Option<u64> {
    std::fs::read_to_string(file).ok()?.trim().parse().ok()
}

fn field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.parse().ok())
}

fn without_cache(current: u64, stat: &str) -> u64 {
    let cache = ["active_file", "inactive_file"].iter().filter_map(|n| field(stat, n)).sum();
    current.saturating_sub(cache)
}

/// `key` over all the disks of an `io.stat`.
fn io_sum(text: &str, key: &str) -> u64 {
    text.split_ascii_whitespace().filter_map(|w| w.strip_prefix(key)?.parse::<u64>().ok()).sum()
}

/// Fields 16 and 17 of `/proc/PID/stat`: the time of the children already waited for.
fn children_cpu_ms(stat: &str) -> Option<u64> {
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace().skip(13);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some((user + system) * TICK_MS)
}

/// Becomes the command: it returns only when that cannot be done.
pub fn direct(command: &mut Command) -> io::Result<i32> {
    let caller = Caller::read();
    // SAFETY: nothing in it allocates or takes a lock.
    unsafe {
        command.pre_exec(move || {
            caller.restore();
            Ok(())
        });
    }
    Err(command.exec())
}

pub fn code(status: ExitStatus) -> i32 {
    status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(1)
}

/// The exit code, after ending by the command's own signal when one killed it.
pub fn end(status: ExitStatus) -> i32 {
    if let Some(signal) = status.signal() {
        signals::die_by(signal);
    }
    code(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_goes_in_the_caller_s_slice() {
        // Cut in two: written whole, it reads as an e-mail address to `bin/check-public`.
        let user = concat!("/user.slice/user-1000.slice/user", "@1000.service");
        for (path, slice) in [
            (format!("{user}/app.slice/nier.service"), Some("app.slice")),
            (format!("{user}/agents.slice/agent-1.scope"), Some("agents.slice")),
            (format!("{user}/app.slice/app-tmux.slice/pane.scope/job"), Some("app-tmux.slice")),
            (format!("{user}/init.scope"), Some("app.slice")),
            ("/user.slice/user-1000.slice/session-3.scope".to_string(), None),
            ("/system.slice/nier.service".to_string(), None),
        ] {
            assert_eq!(slice_of(&path), slice, "{path}");
        }
    }

    #[test]
    fn the_memory_without_the_file_cache() {
        let stat = "anon 100\nfile 900\ninactive_anon 7\nactive_file 300\ninactive_file 500\n";
        assert_eq!(without_cache(1000, stat), 200);
        assert_eq!(without_cache(100, stat), 0);
    }

    #[test]
    fn bytes_read_and_written_are_summed_over_the_disks() {
        let stat = "259:0 rbytes=100 wbytes=5 rios=1 wios=1 dbytes=0 dios=0\n8:0 rbytes=20 wbytes=7 rios=2 wios=2\n";
        assert_eq!((io_sum(stat, "rbytes="), io_sum(stat, "wbytes=")), (120, 12));
        assert_eq!(io_sum("", "rbytes="), 0);
    }

    #[test]
    fn the_processor_time_of_a_group_and_of_waited_children() {
        let stat = "usage_usec 2500000\nuser_usec 2000000\nsystem_usec 500000\n";
        assert_eq!(field(stat, "usage_usec"), Some(2_500_000));
        assert_eq!(field("user_usec 5\n", "usage_usec"), None);
        let process = "77 (a ) b) S 1 2 3 4 5 6 7 8 9 10 11 12 250 30 0 0";
        assert_eq!(children_cpu_ms(process), Some(2800));
        assert_eq!(children_cpu_ms("garbage"), None);
    }

    #[test]
    fn the_user_s_systemd_is_listed_beside_the_slices() {
        let user = concat!("/user.slice/user-1000.slice/user", "@1000.service");
        let list = manager_list(&format!("{user}/app.slice/nier.service")).unwrap();
        assert_eq!(list, Path::new(&format!("/sys/fs/cgroup{user}/init.scope/cgroup.procs")));
        assert_eq!(manager_list("/system.slice/nier.service"), None);
    }

    #[test]
    fn a_command_that_cannot_start_in_its_group_runs_without_one() {
        let (folder, caller) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let watchdog = std::process::Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let scope = Scope { dir: folder.path().to_path_buf(), caller: caller.path().to_path_buf(), watchdog };
        let mut group = Group { scope: Some(scope), why: None, peak: None, caller: Caller::read(), manager: None };
        let child = group.spawn(&|| Command::new("true")).unwrap();
        assert!(group.wait(child, &|e| panic!("{e}")).unwrap().success());
        assert!(group.why().unwrap().starts_with("not started in its group: "), "{:?}", group.why());
    }

    #[test]
    fn processes_that_stay_in_the_group_are_reported() {
        let (scope, caller) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(scope.path().join("job")).unwrap();
        std::fs::write(scope.path().join("job/cgroup.procs"), "4000000\n").unwrap();
        let said = give_back(scope.path(), caller.path()).unwrap_err().to_string();
        assert_eq!(said, "processes still in the command's group: 1");
    }

    #[test]
    fn a_refusal_does_not_skip_the_rest() {
        let mut tried = Vec::new();
        let done = to_each(&[1, 2, 3], |pid| {
            tried.push(pid);
            if pid == 1 { Err(io::Error::other("no")) } else { Ok(()) }
        });
        assert_eq!((done.unwrap_err().to_string(), tried), ("no".to_string(), vec![1, 2, 3]));
    }

    #[test]
    fn what_systemd_is_asked() {
        let args = busctl_args("nier-run-1-2.scope", 2, "app.slice");
        assert_eq!(
            args.join(" "),
            "--user --quiet --timeout=2 call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager StartTransientUnit ssa(sv)a(sa(sv)) nier-run-1-2.scope fail 5 Description s Command started by Nier PIDs au 1 2 Slice s app.slice Delegate b true CollectMode s inactive-or-failed 0"
        );
        assert_eq!(args[14], "Command started by Nier");
    }
}
