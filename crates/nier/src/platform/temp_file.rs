//! A private file of one use, in a private folder.
use super::files::{create_private_dir, write_private_new};
use std::io;
use std::path::{Path, PathBuf};

/// Removed when dropped.
pub struct TempFile(PathBuf);

impl TempFile {
    pub fn new(folder: &Path, what: &str, extension: &str, bytes: &[u8]) -> io::Result<Self> {
        let mut name = [0u8; 8];
        getrandom::fill(&mut name).map_err(|e| io::Error::other(e.to_string()))?;
        create_private_dir(folder)?;
        let file = Self(folder.join(format!("nier-{what}-{}.{extension}", hex::encode(name))));
        write_private_new(&file.0, bytes)?;
        Ok(file)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0)
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(error = %e, "a temporary file was not removed");
        }
    }
}
