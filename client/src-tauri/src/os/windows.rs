use std::ffi::OsString;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::link;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, h};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND};
use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetForegroundWindow, GetWindowPlacement, SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SetWindowPlacement, WINDOWPLACEMENT};

const AFTER: &str = "--after";
const AFTER_WAIT_MS: u32 = 10_000;
const AS: &str = "--as";

/// How the window of the process that relaunched was shown.
#[derive(Debug, PartialEq)]
struct Shown {
    focused: bool,
    show: u32,
    flags: u32,
    rect: [i32; 4],
}

impl Shown {
    fn text(&self) -> String {
        let [left, top, right, bottom] = self.rect;
        format!("{},{},{},{left},{top},{right},{bottom}", u8::from(self.focused), self.show, self.flags)
    }

    fn read(text: &str) -> Option<Self> {
        let numbers: Vec<i32> = text.split(',').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let [focused, show, flags, left, top, right, bottom] = numbers.try_into().ok()?;
        Some(Self { focused: focused == 1, show: show.try_into().ok()?, flags: flags.try_into().ok()?, rect: [left, top, right, bottom] })
    }

    fn of(window: HWND) -> Result<Self, String> {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        // SAFETY: the handle is the one of a live window and `placement` states its own size.
        if unsafe { GetWindowPlacement(window, &mut placement) } == 0 {
            return Err(format!("cannot read the window's place: {}", std::io::Error::last_os_error()));
        }
        let rect = placement.rcNormalPosition;
        // SAFETY: no argument.
        let focused = unsafe { GetForegroundWindow() } == window;
        Ok(Self { focused, show: placement.showCmd, flags: placement.flags, rect: [rect.left, rect.top, rect.right, rect.bottom] })
    }

    fn put(&self, window: HWND) -> Result<(), String> {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, flags: self.flags, ..Default::default() };
        // A plain minimise would take the keyboard from the program the person is in.
        placement.showCmd = if self.show == SW_SHOWMINIMIZED as u32 { SW_SHOWMINNOACTIVE as u32 } else { self.show };
        let [left, top, right, bottom] = self.rect;
        (placement.rcNormalPosition.left, placement.rcNormalPosition.top, placement.rcNormalPosition.right, placement.rcNormalPosition.bottom) = (left, top, right, bottom);
        // SAFETY: the handle is the one of a live window and `placement` states its own size.
        if unsafe { SetWindowPlacement(window, &placement) } == 0 {
            return Err(format!("cannot place the window: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

static BEFORE: OnceLock<Option<Shown>> = OnceLock::new();

fn handle(window: &tauri::WebviewWindow) -> Result<HWND, String> {
    window.hwnd().map(|h| h.0 as HWND).map_err(|e| format!("cannot find the window: {e}"))
}

/// Places the window as the one of the process that relaunched was, when one did; true when it takes the keyboard, once shown.
pub fn reopen(window: &tauri::WebviewWindow) -> Result<Option<bool>, String> {
    let Some(Some(before)) = BEFORE.get() else { return Ok(None) };
    before.put(handle(window)?)?;
    Ok(Some(before.focused))
}

pub fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()).ok_or("USERPROFILE is not set")?;
    Ok(PathBuf::from(home))
}

pub fn state_dir() -> Result<PathBuf, String> {
    Ok(home()?.join(".local").join("state"))
}

pub fn config_dir() -> Option<PathBuf> {
    Some(home().ok()?.join(".config"))
}

static RUNNING: OnceLock<Result<(u64, u64), String>> = OnceLock::new();

// The single-instance plugin would hand a relaunched client back to the old window: wait for it to exit first.
pub fn startup() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == AFTER) {
        if let Some(pid) = args.next().and_then(|p| p.to_str()?.parse().ok()) {
            wait_for_exit(pid);
        }
        let before = args.next().filter(|a| a == AS).and_then(|_| Shown::read(args.next()?.to_str()?));
        let _ = BEFORE.set(before);
    }
    let _ = running_file_id();
}

fn wait_for_exit(pid: u32) {
    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, AFTER_WAIT_MS);
            CloseHandle(process);
        }
    }
}

// canonical, so that it compares equal to the canonical installed path
pub fn running_exe() -> Result<PathBuf, String> {
    std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find the running program: {e}"))
}

pub fn file_id(path: &Path) -> std::io::Result<(u64, u64)> {
    let file = std::fs::File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and `info` is a writable structure of the expected type.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((u64::from(info.dwVolumeSerialNumber), u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)))
}

// read once at start: after an update the same path holds another file
pub fn running_file_id() -> Result<(u64, u64), String> {
    RUNNING.get_or_init(|| running_exe().and_then(|p| file_id(&p).map_err(|e| format!("cannot stat {}: {e}", p.display())))).clone()
}

pub fn installed_bin() -> Result<PathBuf, String> {
    Ok(home()?.join(".local").join("lib").join("nier").join("nier-client.exe"))
}

fn relaunch_args(pid: u32, shown: &str, args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    for flag in [AFTER, AS] {
        if args.first().is_some_and(|a| a == flag) {
            args.drain(..args.len().min(2));
        }
    }
    [AFTER.into(), pid.to_string().into(), AS.into(), shown.into()].into_iter().chain(link::before_link(args)).collect()
}

pub fn relaunch(exe: &Path, window: &tauri::WebviewWindow) -> Result<(), String> {
    let shown = Shown::of(handle(window)?)?;
    let child = std::process::Command::new(exe)
        .args(relaunch_args(std::process::id(), &shown.text(), std::env::args_os().skip(1)))
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    if shown.focused {
        // The new process may only take the keyboard when the one that has it lets it.
        // SAFETY: takes a process id.
        unsafe { AllowSetForegroundWindow(child.id()) };
    }
    std::process::exit(0);
}

/// What Windows runs for this user's `nier:` links, as setup registered it.
pub fn link_command() -> Option<String> {
    let key: Vec<u16> = r"Software\Classes\nier\shell\open\command".encode_utf16().chain([0]).collect();
    let mut data = [0u16; 1024];
    let mut size = size_of_val(&data) as u32;
    // SAFETY: the name is NUL terminated, a null value name reads the default one and `data` holds `size` bytes.
    let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), std::ptr::null(), RRF_RT_REG_SZ, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut size) };
    (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&data[..(size as usize / 2).saturating_sub(1)]))
}

/// The toast is built here because the plugin's cannot carry a link: its click is lost once the banner has gone.
pub fn toast(app_id: &str, uri: &str, title: &str, body: &str) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    let toast = document.CreateElement(h!("toast"))?;
    toast.SetAttribute(h!("launch"), &HSTRING::from(uri))?;
    toast.SetAttribute(h!("activationType"), h!("protocol"))?;
    toast.SetAttribute(h!("duration"), h!("short"))?;
    let visual = document.CreateElement(h!("visual"))?;
    let binding = document.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;
    for text in [title, body] {
        let line = document.CreateElement(h!("text"))?;
        line.SetInnerText(&HSTRING::from(text))?;
        binding.AppendChild(&line)?;
    }
    visual.AppendChild(&binding)?;
    toast.AppendChild(&visual)?;
    let audio = document.CreateElement(h!("audio"))?;
    audio.SetAttribute(h!("silent"), h!("true"))?;
    toast.AppendChild(&audio)?;
    document.AppendChild(&toast)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?.Show(&ToastNotification::CreateToastNotification(&document)?)
}

#[cfg(test)]
mod tests {
    use super::{Shown, relaunch_args};

    #[test]
    fn a_relaunch_names_this_process_once() {
        assert_eq!(relaunch_args(7, "a", ["--x".into()]), ["--after", "7", "--as", "a", "--x"]);
        assert_eq!(relaunch_args(8, "b", ["--after".into(), "7".into(), "--as".into(), "a".into(), "--x".into()]), ["--after", "8", "--as", "b", "--x"]);
        assert_eq!(relaunch_args(9, "c", ["--link".into(), "nier:topic/1".into()]), ["--after", "9", "--as", "c"]);
    }

    #[test]
    fn a_relaunch_carries_how_the_window_was_shown() {
        let shown = Shown { focused: true, show: 3, flags: 2, rect: [-8, 0, 1272, 752] };
        assert_eq!(Shown::read(&shown.text()), Some(shown));
        assert_eq!(Shown::read("1,3,2,0,0,10"), None);
        assert_eq!(Shown::read("1,x,2,0,0,10,10"), None);
    }
}
