pub mod ingest;

use crate::config::{Config, Runner};
use crate::platform::{files, run::Usage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub v: u32,
    pub id: String,
    pub worker: String,
    pub pid: u32,
    pub start: u64,
    pub program: String,
    /// The command and the folder as hashes: never their text.
    pub words_hash: String,
    pub folder: String,
    pub queued: i64,
    pub started: i64,
    pub end: Option<End>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct End {
    pub at: i64,
    pub code: i32,
    pub usage: Usage,
    pub left: u32,
    pub why: Option<String>,
}

/// The whole file at once: a reader never sees half a record.
pub fn write(dir: &Path, record: &Record) -> io::Result<()> {
    let tmp = dir.join(format!("{}.json.tmp", record.id));
    files::write_private(&tmp, &serde_json::to_vec(record)?)?;
    std::fs::rename(tmp, dir.join(format!("{}.json", record.id)))
}

pub fn read(file: &Path) -> io::Result<Record> {
    Ok(serde_json::from_slice(&std::fs::read(file)?)?)
}

pub fn on(dir: &Path) -> bool {
    dir.join("on").is_file()
}

/// The secret of this computer: without it, a hash cannot be matched by trying commands.
pub fn key(dir: &Path) -> io::Result<Vec<u8>> {
    std::fs::read(dir.join("key"))
}

pub fn keyed(key: &[u8], text: &[u8]) -> String {
    hex::encode(&Sha256::new().chain_update(key).chain_update(text).finalize()[..16])
}

fn make_key(dir: &Path) -> io::Result<()> {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).map_err(|e| io::Error::other(e.to_string()))?;
    match files::write_private_new(&dir.join("key"), hex::encode(secret).as_bytes()) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        made => made,
    }
}

pub fn dir(config: &Config) -> PathBuf {
    config.db_path.parent().unwrap_or(Path::new(".")).join("command-runs")
}

/// What a conversation is given so that `nier run` records its commands: nothing when the runner is off.
pub fn worker_env(config: &Config) -> Vec<(String, String)> {
    match config.runner {
        Runner::Off => Vec::new(),
        Runner::BuiltIn => vec![("NIER_RUN_DIR".into(), dir(config).to_string_lossy().into_owned())],
    }
}

/// Makes the file `on` follow the setting: conversations already open obey it at once.
pub fn switch(config: &Config) -> io::Result<()> {
    let dir = dir(config);
    match config.runner {
        Runner::BuiltIn => {
            files::create_private_dir(&dir)?;
            make_key(&dir)?;
            files::write_private(&dir.join("on"), b"")
        }
        Runner::Off => match std::fs::remove_file(dir.join("on")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(end: Option<End>) -> Record {
        Record { v: 1, id: "7-8".into(), worker: "w".into(), pid: 8, start: 9, program: "cargo".into(), words_hash: "h".into(), folder: "f".into(), queued: 7, started: 7, end }
    }

    #[test]
    fn a_record_is_read_back_and_replaces_the_one_before() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("7-8.json");
        write(dir.path(), &record(None)).unwrap();
        assert_eq!(read(&file).unwrap(), record(None));
        let usage = Usage { cpu_ms: Some(1), peak: None, peak_full: Some(2), read: Some(3), written: None };
        let ended = record(Some(End { at: 10, code: 3, usage, left: 1, why: Some("none".into()) }));
        write(dir.path(), &ended).unwrap();
        assert_eq!(read(&file).unwrap(), ended);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_half_written_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("7-8.json");
        write(dir.path(), &record(None)).unwrap();
        let whole = std::fs::read(&file).unwrap();
        std::fs::write(&file, &whole[..whole.len() / 2]).unwrap();
        assert!(read(&file).is_err());
    }

    #[test]
    fn the_switch_is_the_file_on() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!on(dir.path()));
        std::fs::write(dir.path().join("on"), "").unwrap();
        assert!(on(dir.path()));
    }
}
