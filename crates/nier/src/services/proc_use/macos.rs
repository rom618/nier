use super::Holders;
use std::io;
use std::path::{Path, PathBuf};

pub fn holders(_proc_root: &Path, _scope: &Path, _paths: &[PathBuf]) -> io::Result<Holders> {
    Err(io::Error::other("not built yet on macOS"))
}
