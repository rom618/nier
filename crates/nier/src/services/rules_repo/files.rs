//! Reading the files of a repository: regular files inside it, text only, nothing hidden in them.

use crate::platform::dirs;
use std::path::{Component, Path, PathBuf};

pub const TEXT_MAX_BYTES: usize = 32 * 1024;
/// A page read on demand is not sent, so it may be long.
const PAGE_MAX_BYTES: usize = 256 * 1024;
const PAGES_MAX: usize = 200;
const DEPTH_MAX: usize = 5;

/// Characters that show nothing or reorder what is shown. The zero-width joiner of emoji is kept.
fn hidden(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

pub fn visible(text: &str, of: &str) -> Result<(), String> {
    match text.chars().find(|c| hidden(*c)) {
        Some(c) => Err(format!("{of}: hidden characters (U+{:04X})", u32::from(c))),
        None => Ok(()),
    }
}

/// The path of `relative` in the repository, links followed only as long as they stay inside it.
pub fn inside(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if relative.is_empty() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("{relative}: outside the repository"));
    }
    let real = dirs::canonical(&root.join(path)).map_err(|_| format!("{relative} is not a file of the repository"))?;
    if !real.starts_with(root) {
        return Err(format!("{relative}: a link that leads outside the repository"));
    }
    Ok(real)
}

fn read(path: &Path, name: &str, max: usize) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{name} is not a file of the repository"));
    }
    if meta.len() > max as u64 {
        return Err(format!("{name} is over {} KB", max / 1024));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).replace("\r\n", "\n");
    visible(&text, name)?;
    Ok(text)
}

/// The text of one listed file.
pub fn text(root: &Path, relative: &str) -> Result<String, String> {
    read(&inside(root, relative)?, relative, TEXT_MAX_BYTES)
}

pub struct Page {
    pub path: PathBuf,
    pub title: String,
    pub summary: String,
    pub text: String,
}

fn page(root: &Path, relative: &str) -> Result<Page, String> {
    let path = inside(root, relative)?;
    let text = read(&path, relative, PAGE_MAX_BYTES)?;
    let heading = text.lines().find_map(|l| l.strip_prefix("# "));
    let name = Path::new(relative).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let summary = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#') && *l != "---").unwrap_or("");
    Ok(Page { title: heading.unwrap_or(&name).trim().to_string(), summary: summary.chars().take(120).collect(), path, text })
}

fn walk(root: &Path, relative: &str, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    let folder = inside(root, relative)?;
    let entries = std::fs::read_dir(&folder).map_err(|_| format!("{relative} is not a folder of the repository"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{relative}: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let below = format!("{relative}/{name}");
        let kind = entry.file_type().map_err(|e| format!("{below}: {e}"))?;
        if kind.is_dir() && depth < DEPTH_MAX {
            walk(root, &below, depth + 1, out)?;
        } else if !kind.is_dir() && name.ends_with(".md") {
            visible(&name, &below)?;
            out.push(below);
        }
        if out.len() > PAGES_MAX {
            return Err(format!("{relative} holds more than {PAGES_MAX} pages"));
        }
    }
    Ok(())
}

/// The markdown pages of a listed folder, by name.
pub fn pages(root: &Path, relative: &str) -> Result<Vec<Page>, String> {
    let mut found = Vec::new();
    walk(root, relative.trim_end_matches('/'), 1, &mut found)?;
    found.sort();
    found.iter().map(|relative| page(root, relative)).collect()
}
