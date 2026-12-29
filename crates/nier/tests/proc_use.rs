#![cfg(unix)]
use nier::services::proc_use::{self, Holder, How};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn folder() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let scope = dir.path().canonicalize().unwrap();
    let target = scope.join("target");
    std::fs::create_dir_all(&target).unwrap();
    (dir, scope, target)
}

fn holder(scope: &Path, target: &PathBuf, wanted: How) -> Option<Holder> {
    let start = Instant::now();
    loop {
        let call = Instant::now();
        let found = proc_use::holders(Path::new("/proc"), scope, std::slice::from_ref(target)).unwrap().held.remove(target);
        let took = call.elapsed();
        println!("one lookup: {took:?}");
        if found.as_ref().is_some_and(|h| h.how == wanted) {
            println!("proved: 4 {wanted:?} seen, one lookup {took:?}");
        }
        if found.as_ref().is_some_and(|h| h.how == wanted) || start.elapsed() > Duration::from_secs(10) {
            return found;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The child of the tests below: a program of Apple takes no library and maps nothing on demand.
#[test]
fn stand_in() {
    if std::env::var_os("NIER_STAND_IN").is_none() {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(path) = std::env::var_os("NIER_STAND_IN_MAPS") {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open(path).unwrap();
        let at = unsafe { libc::mmap(std::ptr::null_mut(), 1, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        assert_ne!(at, libc::MAP_FAILED);
    }
    std::thread::sleep(Duration::from_secs(60));
}

fn stand_in_of(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.args(["--exact", "stand_in"]).env("NIER_STAND_IN", "1").stdout(Stdio::null());
    command
}

#[test]
fn a_real_process_with_its_cwd_inside_a_folder_is_found() {
    let (_dir, scope, target) = folder();
    let child = Running(Command::new("sleep").arg("60").current_dir(&target).spawn().unwrap());
    let holder = holder(&scope, &target, How::Cwd).expect("the sleep process");
    assert_eq!((holder.pid, holder.comm.as_str(), holder.how), (child.0.id(), "sleep", How::Cwd));
}

#[test]
fn a_real_process_with_a_file_of_a_folder_open_is_found() {
    let (_dir, scope, target) = folder();
    std::fs::write(target.join("open.txt"), "x").unwrap();
    let child = Running(Command::new("sh").args(["-c", "exec 3<\"$1\"; exec sleep 60", "_"]).arg(target.join("open.txt")).spawn().unwrap());
    let found = holder(&scope, &target, How::OpenFile).map(|h| (h.pid, h.how));
    assert_eq!(found, Some((child.0.id(), How::OpenFile)));
}

#[test]
fn a_real_program_that_lies_in_a_folder_is_found() {
    let (_dir, scope, target) = folder();
    let program = target.join("program");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    // Another test may fork while the copy is still open for writing.
    let child = loop {
        match stand_in_of(&program).spawn() {
            Ok(child) => break Running(child),
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("{e}"),
        }
    };
    let found = holder(&scope, &target, How::Exe).map(|h| (h.pid, h.how));
    assert_eq!(found, Some((child.0.id(), How::Exe)));
}

#[cfg(target_os = "linux")]
#[test]
fn a_real_process_that_only_maps_a_file_of_a_folder_is_found() {
    let (_dir, scope, target) = folder();
    let library = target.join("preloaded.so");
    let zlib = ["/lib/x86_64-linux-gnu/libz.so.1", "/usr/lib64/libz.so.1", "/usr/lib/libz.so.1"].into_iter().find(|p| Path::new(p).exists()).unwrap();
    std::fs::copy(zlib, &library).unwrap();
    let child = Running(Command::new("sleep").arg("60").env("LD_PRELOAD", &library).spawn().unwrap());
    let found = holder(&scope, &target, How::Map).map(|h| (h.pid, h.how));
    assert_eq!(found, Some((child.0.id(), How::Map)));
}

#[cfg(target_os = "macos")]
#[test]
fn a_real_process_that_only_maps_a_file_of_a_folder_is_found() {
    let (_dir, scope, target) = folder();
    let mapped = target.join("mapped.bin");
    std::fs::write(&mapped, "x").unwrap();
    let child = Running(stand_in_of(&std::env::current_exe().unwrap()).env("NIER_STAND_IN_MAPS", &mapped).spawn().unwrap());
    let found = holder(&scope, &target, How::Map).map(|h| (h.pid, h.how));
    assert_eq!(found, Some((child.0.id(), How::Map)));
}
