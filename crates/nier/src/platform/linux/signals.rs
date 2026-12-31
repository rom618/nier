//! The signals of `nier run`, held back and read one at a time, so that the command gets each one sent to `nier run`.

use libc::{c_int, sigset_t};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Sent by a terminal to its whole foreground group, the command included.
const TYPED: [c_int; 8] = [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP, libc::SIGTSTP, libc::SIGWINCH, libc::SIGCONT, libc::SIGTTIN, libc::SIGTTOU];
/// Raised by a fault of the program itself: these cannot wait.
const FAULTS: [c_int; 6] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGFPE, libc::SIGILL, libc::SIGTRAP, libc::SIGSYS];

static PIPE_IGNORED: AtomicBool = AtomicBool::new(false);

extern "C" fn remember_pipe() {
    PIPE_IGNORED.store(handler(libc::SIGPIPE) == libc::SIG_IGN, Ordering::Relaxed);
}

// Before `main`: Rust's startup ignores SIGPIPE, and what the caller had is lost after it.
#[used]
#[unsafe(link_section = ".init_array")]
static REMEMBER_PIPE: extern "C" fn() = remember_pipe;

/// What the caller handed down and Rust or `nier run` changes: the command gets it back.
#[derive(Clone, Copy)]
pub struct Caller {
    mask: sigset_t,
    children_ignored: bool,
}

impl Caller {
    pub fn read() -> Caller {
        let mut mask = none();
        change_mask(libc::SIG_BLOCK, &none(), Some(&mut mask));
        Caller { mask, children_ignored: handler(libc::SIGCHLD) == libc::SIG_IGN }
    }

    /// Under a caller that ignores SIGCHLD the system reaps a child before its end is known.
    pub fn wait_for_children() {
        set(libc::SIGCHLD, libc::SIG_DFL);
    }

    /// Between fork and exec: nothing here allocates or takes a lock.
    pub fn restore(&self) {
        if self.children_ignored {
            set(libc::SIGCHLD, libc::SIG_IGN);
        }
        if PIPE_IGNORED.load(Ordering::Relaxed) {
            set(libc::SIGPIPE, libc::SIG_IGN);
        }
        change_mask(libc::SIG_SETMASK, &self.mask, None);
    }
}

fn handler(signal: c_int) -> libc::sighandler_t {
    // SAFETY: with no new action `sigaction` only reads into a zeroed structure.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(signal, std::ptr::null(), &mut old);
        old.sa_sigaction
    }
}

fn set(signal: c_int, to: libc::sighandler_t) -> libc::sighandler_t {
    // SAFETY: `to` is the default, ignore, or what `signal` itself returned.
    unsafe { libc::signal(signal, to) }
}

fn none() -> sigset_t {
    // SAFETY: `sigemptyset` initialises the set it is given.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        set
    }
}

fn only(signal: c_int) -> sigset_t {
    let mut set = none();
    // SAFETY: the set is initialised.
    unsafe { libc::sigaddset(&mut set, signal) };
    set
}

fn change_mask(how: c_int, with: &sigset_t, old: Option<&mut sigset_t>) {
    let old = old.map_or(std::ptr::null_mut(), |o| o as *mut sigset_t);
    // SAFETY: both sets are initialised or null.
    unsafe { libc::pthread_sigmask(how, with, old) };
}

/// Holds back every signal that can wait, until `next` reads it.
pub fn hold() -> sigset_t {
    let mut held = none();
    // SAFETY: the set is initialised.
    unsafe {
        libc::sigfillset(&mut held);
        for fault in FAULTS {
            libc::sigdelset(&mut held, fault);
        }
    }
    change_mask(libc::SIG_BLOCK, &held, None);
    held
}

/// The next of the held signals, or none after `limit`.
pub fn next(held: &sigset_t, limit: Duration) -> Option<libc::siginfo_t> {
    let limit = libc::timespec { tv_sec: limit.as_secs() as libc::time_t, tv_nsec: limit.subsec_nanos().into() };
    // SAFETY: the set and the limit are initialised, and `info` is only read when a signal filled it.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        (libc::sigtimedwait(held, &mut info, &limit) > 0).then_some(info)
    }
}

/// The process that sent it: none for a signal of the system or of a terminal.
pub fn sender(info: &libc::siginfo_t) -> Option<u32> {
    // SAFETY: a code of 0 or less is a signal sent by a process, which fills the sender.
    (info.si_code <= 0).then(|| unsafe { info.si_pid() } as u32)
}

/// Whether a terminal sent it to the command's group too.
pub fn typed(info: &libc::siginfo_t, child: u32) -> bool {
    // SAFETY: plain system calls.
    let (same_group, leader) = unsafe { (libc::getpgid(child as libc::pid_t) == libc::getpgrp(), libc::getsid(0) == libc::getpid()) };
    // A terminal that closes sends SIGHUP to the leader of its session alone.
    let alone = info.si_signo == libc::SIGHUP && leader;
    info.si_code == libc::SI_KERNEL && TYPED.contains(&info.si_signo) && same_group && !alone
}

/// Stops as the command was stopped, until something continues this process.
pub fn stop_as(signal: c_int) {
    // The terminal that stopped the command sent this process the same: one stop, not two.
    next(&only(signal), Duration::ZERO);
    let before = set(signal, libc::SIG_DFL);
    change_mask(libc::SIG_UNBLOCK, &only(signal), None);
    // SAFETY: a plain system call.
    unsafe { libc::raise(signal) };
    change_mask(libc::SIG_BLOCK, &only(signal), None);
    set(signal, before);
}

/// Ends by the signal that ended the command, so that the caller sees what it would have seen.
pub fn die_by(signal: c_int) {
    let none_kept = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: plain system calls. A second core file would replace the command's.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none_kept) };
    set(signal, libc::SIG_DFL);
    change_mask(libc::SIG_UNBLOCK, &only(signal), None);
    // SAFETY: a plain system call.
    unsafe { libc::raise(signal) };
}
