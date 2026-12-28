//! The pictures kept in `out/captures/`: names that never repeat, and the "before" of an "after".
use super::request::{Size, Theme, When};
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_files::{self, Areas, OUT};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "out/captures";
const FILE_MAX: usize = 10 << 20;

fn io(e: std::io::Error) -> ServiceError {
    ServiceError::Internal(format!("save a capture: {e}"))
}

/// Made if needed, and refused when a link leads it out of the topic.
pub fn folder(areas: &Areas) -> ServiceResult<PathBuf> {
    std::fs::create_dir_all(areas.folder.join(OUT)).map_err(io)?;
    topic_files::resolve(areas, OUT)?;
    std::fs::create_dir_all(areas.folder.join(FOLDER)).map_err(io)?;
    topic_files::resolve(areas, FOLDER)
}

pub fn stem(name: &str, when: Option<When>, size: &Size, theme: Theme) -> String {
    let when = when.map(|w| format!("-{}", w.as_str())).unwrap_or_default();
    format!("{name}{when}-{}-{}", size.label, theme.as_str())
}

/// The app keeps an opened picture by its path: a file is never written over.
pub fn write(folder: &Path, stem: &str, stamp: &str, png: &[u8]) -> ServiceResult<String> {
    if png.len() > FILE_MAX {
        return Err(ServiceError::Conflict("The picture is over 10 MB. Take a smaller size, or crop to an element.".into()));
    }
    let mut again = 1;
    loop {
        let name = if again == 1 { format!("{stem}-{stamp}.png") } else { format!("{stem}-{stamp}-{again}.png") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(folder.join(&name)) {
            Ok(mut file) => {
                file.write_all(png).map_err(io)?;
                return Ok(format!("{FOLDER}/{name}"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => again += 1,
            Err(e) => return Err(io(e)),
        }
    }
}

/// The latest "before" of the same name, size and theme.
pub fn latest_before(folder: &Path, name: &str, size: &Size, theme: Theme) -> Option<String> {
    let start = format!("{}-", stem(name, Some(When::Before), size, theme));
    let stamped = |file: &str| file.strip_prefix(&start).and_then(|rest| rest.strip_suffix(".png")).is_some_and(|stamp| stamp.starts_with(|c: char| c.is_ascii_digit()) && stamp.chars().all(|c| c.is_ascii_digit() || c == '-'));
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let written = entry.metadata().ok()?.modified().ok()?;
            stamped(&file).then_some((written, file))
        })
        .max()
        .map(|(_, file)| format!("{FOLDER}/{file}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> Size {
        Size { label: "desktop".into(), width: 1440, height: 900, scale: 1, touch: false }
    }

    #[test]
    fn two_calls_in_the_same_second_keep_both_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let first = write(dir.path(), "a-desktop-light", "1228-143205", b"1").unwrap();
        let second = write(dir.path(), "a-desktop-light", "1228-143205", b"2").unwrap();
        assert_eq!((first.as_str(), second.as_str()), ("out/captures/a-desktop-light-1228-143205.png", "out/captures/a-desktop-light-1228-143205-2.png"));
        assert_eq!(std::fs::read(dir.path().join("a-desktop-light-1228-143205.png")).unwrap(), b"1");
    }

    #[test]
    fn the_before_is_the_latest_of_the_same_name_size_and_theme() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(latest_before(dir.path(), "save", &size(), Theme::Light), None);
        for (stem, stamp) in [("save-before-desktop-light", "1231-235959"), ("save-before-desktop-light", "0101-000001"), ("save-before-desktop-dark", "0102-000000"), ("save-button-before-desktop-light", "0103-000000"), ("save-after-desktop-light", "0104-000000")] {
            write(dir.path(), stem, stamp, b"x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(latest_before(dir.path(), "save", &size(), Theme::Light).as_deref(), Some("out/captures/save-before-desktop-light-0101-000001.png"));
    }

    #[cfg(unix)]
    #[test]
    fn a_captures_folder_leading_out_of_the_topic_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let areas = Areas::new(dir.path().join("topic"), dir.path().join("scratch"));
        std::fs::create_dir_all(areas.folder.join(OUT)).unwrap();
        std::os::unix::fs::symlink(dir.path(), areas.folder.join(FOLDER)).unwrap();
        assert!(folder(&areas).is_err());
    }
}
