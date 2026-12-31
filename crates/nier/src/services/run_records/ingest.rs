//! Takes the records `nier run` leaves into the database.

use super::{Record, dir, read};
use crate::AppState;
use crate::config::Runner;
use crate::db::{command_runs, workers};
use crate::error::{ServiceError, ServiceResult};
use crate::platform::proc;
use crate::util::sync::lock;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const ROW_FROM_CPU_MS: u64 = 1000;
pub const KEEP_DAYS: i64 = 90;
const EVERY: Duration = Duration::from_secs(5);
/// How long a file that cannot be used is left to be looked at.
const UNREADABLE_KEPT: Duration = Duration::from_secs(24 * 3600);
const PRUNE_CHUNK: i64 = 5000;
const VERSION: u64 = 1;

/// Files already warned about, so that a pass every few seconds says each only once.
static SAID: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub rows: usize,
    pub added: usize,
    pub lost: usize,
    pub refused: usize,
}

/// Reads each record whose command is over, or whose supervisor died.
pub async fn pass(state: &AppState, start_time: &(dyn Fn(u32) -> Option<u64> + Sync)) -> ServiceResult<Report> {
    let mut report = Report::default();
    let entries = match std::fs::read_dir(dir(&state.config)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(report),
        entries => entries.map_err(failed)?,
    };
    for entry in entries {
        let file = entry.map_err(failed)?.path();
        match file.extension().and_then(|e| e.to_str()) {
            Some("json") => {
                if let Err(e) = take(state, &file, start_time, &mut report).await {
                    tracing::warn!(error = %e, file = %file.display(), "command record not taken in");
                }
            }
            Some("tmp") if older_than(&file, UNREADABLE_KEPT) => remove(&file).map_err(failed)?,
            _ => {}
        }
    }
    Ok(report)
}

async fn take(state: &AppState, file: &Path, start_time: &(dyn Fn(u32) -> Option<u64> + Sync), report: &mut Report) -> ServiceResult<()> {
    let Some(mut record) = load(file).map_err(failed)? else { return Ok(()) };
    if record.end.is_none() {
        if start_time(record.pid) == Some(record.start) {
            return Ok(());
        }
        // It may have written its end just before it left.
        let Some(again) = load(file).map_err(failed)? else { return Ok(()) };
        record = again;
    }
    match workers::thread_of_token(&state.pool, &record.worker).await? {
        Some(thread) => store(state, thread, &record, report).await?,
        None => {
            tracing::warn!(id = %record.id, "command record of no known conversation");
            report.refused += 1;
        }
    }
    remove(file).map_err(failed)
}

fn failed(error: io::Error) -> ServiceError {
    ServiceError::Internal(format!("command records: {error}"))
}

/// The record, or nothing for a file that cannot be used now.
fn load(file: &Path) -> io::Result<Option<Record>> {
    let later = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["v"].as_u64()).is_some_and(|v| v > VERSION);
    if later {
        say_once(file, "command record of a later Nier, left alone");
        return Ok(None);
    }
    match read(file) {
        Ok(record) => Ok(Some(record)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) if older_than(file, UNREADABLE_KEPT) => remove(file).map(|()| None),
        Err(e) => {
            say_once(file, &format!("command record not readable: {e}"));
            Ok(None)
        }
    }
}

async fn store(state: &AppState, thread_id: i64, record: &Record, report: &mut Report) -> ServiceResult<()> {
    let end = record.end.as_ref();
    let usage = end.map(|e| e.usage).unwrap_or_default();
    if let Some(cpu) = usage.cpu_ms.filter(|cpu| *cpu < ROW_FROM_CPU_MS) {
        command_runs::count_in_day(&state.pool, thread_id, record.started, number(cpu)).await?;
        report.added += 1;
        return Ok(());
    }
    let run = command_runs::Run {
        id: &record.id,
        thread_id,
        program: &record.program,
        words_hash: &record.words_hash,
        folder: &record.folder,
        queued: record.queued,
        started: record.started,
        ended: end.map(|e| e.at),
        result: if end.is_some() { "done" } else { "lost" },
        exit_code: end.map(|e| e.code),
        cpu_ms: usage.cpu_ms.map(number),
        peak: usage.peak.map(number),
        peak_full: usage.peak_full.map(number),
        read_bytes: usage.read.map(number),
        written_bytes: usage.written.map(number),
        left_behind: end.map_or(0, |e| i64::from(e.left)),
    };
    command_runs::insert(&state.pool, &run).await?;
    report.rows += 1;
    report.lost += usize::from(end.is_none());
    Ok(())
}

fn number(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn older_than(file: &Path, age: Duration) -> bool {
    std::fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|since| since > age))
}

fn remove(file: &Path) -> io::Result<()> {
    lock(&SAID).remove(file);
    std::fs::remove_file(file)
}

fn say_once(file: &Path, what: &str) {
    if lock(&SAID).insert(file.to_path_buf()) {
        tracing::warn!(file = %file.display(), "{what}");
    }
}

fn holds_a_record(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.path().extension().is_some_and(|x| x == "json")))
}

/// Every few seconds while the runner is on; off, until the commands still running have been taken in.
pub fn spawn(state: AppState) {
    let dir = dir(&state.config);
    if !dir.is_dir() {
        return;
    }
    tokio::spawn(async move {
        loop {
            if let Err(e) = pass(&state, &proc::start_time).await {
                tracing::warn!(error = %e, "command records not read");
            }
            if state.config.runner == Runner::Off && !holds_a_record(&dir) {
                break;
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

pub async fn prune(state: &AppState, now: i64) -> ServiceResult<u64> {
    let cutoff = now - KEEP_DAYS * 24 * 3600 * 1000;
    let mut total = 0;
    loop {
        let runs = command_runs::delete_runs_before(&state.pool, cutoff, PRUNE_CHUNK).await?;
        let days = command_runs::delete_days_before(&state.pool, cutoff, PRUNE_CHUNK).await?;
        total += runs + days;
        if runs.max(days) < PRUNE_CHUNK as u64 {
            return Ok(total);
        }
        tokio::task::yield_now().await;
    }
}
