//! The programs of a release put where they run from.

use super::{install_program, same_bytes};
use crate::platform::files;
use std::io;
use std::path::Path;

/// Where the desktop client of a Mac is installed, under the home folder.
pub const APP: &str = "Applications/Nier.app";

pub fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Puts the application `source` at `app`, whole: the one there is moved aside only once the copy is complete.
pub fn place_app(source: &Path, app: &Path) -> io::Result<()> {
    let (fresh, old) = (app.with_extension("app.tmp"), app.with_extension("app.old"));
    for left in [&fresh, &old] {
        if left.exists() {
            std::fs::remove_dir_all(left)?;
        }
    }
    copy_tree(source, &fresh)?;
    let replaced = app.exists();
    if replaced {
        std::fs::rename(app, &old)?;
    }
    std::fs::rename(&fresh, app)?;
    if replaced {
        std::fs::remove_dir_all(&old)?;
    }
    Ok(())
}

/// An update replaces the application only where one is installed.
pub fn update_app(release: &Path, app: &Path) -> io::Result<()> {
    let source = release.join("Nier.app");
    if !source.is_dir() || !app.is_dir() {
        return Ok(());
    }
    place_app(&source, app)
}

/// The desktop client of a release in place of the installed one.
#[cfg(not(target_os = "macos"))]
pub fn install_client(dir: &Path, release: &Path) -> anyhow::Result<()> {
    install_program(dir, release, "nier-client")
}

#[cfg(target_os = "macos")]
pub fn install_client(_: &Path, release: &Path) -> anyhow::Result<()> {
    let home = crate::platform::dirs::home_opt().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    Ok(update_app(release, &home.join(APP))?)
}

/// Windows only: `nierw.exe`, which runs for as long as the session.
pub(super) fn install_supervisor(dir: &Path, release: &Path, log: &dyn Fn(&str)) -> anyhow::Result<()> {
    let name = files::exe_name("nierw");
    let built = release.join(&name);
    if !cfg!(windows) || !built.is_file() || same_bytes(&built, &dir.join(&name)) {
        return Ok(());
    }
    install_program(dir, release, "nierw")?;
    log("nierw.exe replaced: the supervisor that runs stays the previous one until the next login, or `nier service quit` then `nier service start nier`");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(at: &Path, holds: &str) {
        std::fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
        std::fs::write(at.join("Contents/MacOS/nier-client"), holds).unwrap();
    }

    #[test]
    fn an_update_replaces_the_installed_application_whole_and_installs_none() {
        let dir = tempfile::tempdir().unwrap();
        let (release, installed) = (dir.path().join("release"), dir.path().join("Applications/Nier.app"));
        app(&release.join("Nier.app"), "new");
        update_app(&release, &installed).unwrap();
        assert!(!installed.exists(), "no application was installed");
        app(&installed, "old");
        std::fs::write(installed.join("Contents/gone-in-the-new-one"), "x").unwrap();
        std::fs::create_dir_all(installed.with_extension("app.tmp").join("half")).unwrap();
        update_app(&release, &installed).unwrap();
        assert_eq!(std::fs::read_to_string(installed.join("Contents/MacOS/nier-client")).unwrap(), "new");
        assert!(!installed.join("Contents/gone-in-the-new-one").exists());
        let left: Vec<_> = std::fs::read_dir(installed.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["Nier.app"]);
        update_app(&dir.path().join("no-release"), &installed).unwrap();
        assert!(installed.is_dir());
    }
}
