//! Where each engine keeps its session files, and which session each one is.

use super::{Found, ms_of};
use crate::engine::claude_code::transcript::parse_timestamp_ms;
use crate::engine::{EngineKind, codex};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const HEAD_LINES: usize = 40;
const MAX_DEPTH: usize = 8;

pub(super) fn read_head(path: &Path) -> Vec<Value> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut reader = BufReader::new(file);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    for _ in 0..HEAD_LINES {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
            out.push(v);
        }
    }
    out
}

fn found_of(engine: &'static str, session_id: String, agent_id: String, path: PathBuf, cwd: Option<String>, started: Option<i64>) -> Option<Found> {
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = ms_of(meta.modified());
    Some(Found { engine, session_id, agent_id, path, start_cwd: cwd, started: started.unwrap_or(mtime), size: meta.len() as i64, mtime })
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    v.sort();
    v
}

fn is_jsonl(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "jsonl")
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn claude_head(path: &Path) -> (Option<String>, Option<i64>) {
    let mut cwd = None;
    let mut started = None;
    for v in read_head(path) {
        if cwd.is_none() {
            cwd = v.get("cwd").and_then(Value::as_str).map(str::to_string);
        }
        if started.is_none() {
            started = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        }
        if cwd.is_some() && started.is_some() {
            break;
        }
    }
    (cwd, started)
}

fn discover_claude(root: &Path, out: &mut Vec<Found>) {
    for project in sorted_entries(root).into_iter().filter(|p| p.is_dir()) {
        for entry in sorted_entries(&project) {
            if entry.is_file() && is_jsonl(&entry) {
                let (cwd, started) = claude_head(&entry);
                out.extend(found_of(EngineKind::ClaudeCode.id(), stem(&entry), String::new(), entry, cwd, started));
            } else if entry.is_dir() {
                let session = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                for file in sorted_entries(&entry.join("subagents")) {
                    let Some(agent) = stem(&file).strip_prefix("agent-").map(str::to_string) else { continue };
                    if !is_jsonl(&file) {
                        continue;
                    }
                    let (cwd, started) = claude_head(&file);
                    out.extend(found_of(EngineKind::ClaudeCode.id(), session.clone(), agent, file, cwd, started));
                }
            }
        }
    }
}

fn discover_pi(root: &Path, out: &mut Vec<Found>) {
    for dir in sorted_entries(root).into_iter().filter(|p| p.is_dir()) {
        for file in sorted_entries(&dir).into_iter().filter(|p| p.is_file() && is_jsonl(p)) {
            let head = read_head(&file);
            let first = head.iter().find(|v| v.get("type").and_then(Value::as_str) == Some("session"));
            let id = first.and_then(|v| v.get("id").and_then(Value::as_str)).map(str::to_string).unwrap_or_else(|| stem(&file).rsplit('_').next().unwrap_or("").to_string());
            let cwd = first.and_then(|v| v.get("cwd").and_then(Value::as_str)).map(str::to_string);
            let started = first.and_then(|v| v.get("timestamp").and_then(Value::as_str)).and_then(parse_timestamp_ms);
            if id.is_empty() {
                continue;
            }
            out.extend(found_of(EngineKind::Pi.id(), id, String::new(), file, cwd, started));
        }
    }
}

/// Each file with the session that spawned it, if one did.
fn discover_codex(root: &Path, out: &mut Vec<(Found, Option<String>)>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in sorted_entries(&dir) {
            if entry.is_dir() {
                stack.push(entry);
            } else if is_jsonl(&entry) {
                let meta = std::fs::File::open(&entry).ok().and_then(|f| {
                    let mut r = BufReader::new(f);
                    let mut line = String::new();
                    for _ in 0..HEAD_LINES {
                        line.clear();
                        if r.read_line(&mut line).ok()? == 0 {
                            return None;
                        }
                        if let Some(m) = codex::session_meta(&line) {
                            return Some(m);
                        }
                    }
                    None
                });
                let (id, cwd, started, parent) = match meta {
                    Some(m) => (m.id, m.cwd, m.timestamp, m.parent),
                    None => (stem(&entry), None, None, None),
                };
                out.extend(found_of(EngineKind::Codex.id(), id, String::new(), entry, cwd, started).map(|found| (found, parent)));
            }
        }
    }
}

/// A Codex sub-agent has a file of its own: it is filed under the session at the top of its parents.
fn under_their_roots(found: Vec<(Found, Option<String>)>) -> impl Iterator<Item = Found> {
    let parents: HashMap<String, Option<String>> = found.iter().map(|(f, parent)| (f.session_id.clone(), parent.clone())).collect();
    found.into_iter().map(move |(mut f, parent)| {
        let mut root = None;
        let mut next = parent;
        for _ in 0..MAX_DEPTH {
            let Some((id, above)) = next.and_then(|id| parents.get(&id).map(|above| (id, above.clone()))) else { break };
            (root, next) = (Some(id), above);
        }
        if let Some(root) = root {
            f.agent_id = std::mem::replace(&mut f.session_id, root);
        }
        f
    })
}

pub fn discover(cfg: &crate::config::Config) -> Vec<Found> {
    let mut out = Vec::new();
    let mut codex = Vec::new();
    for profile in crate::engine::profile::profiles() {
        for dir in (profile.session_dirs)(cfg) {
            match profile.kind {
                EngineKind::ClaudeCode => discover_claude(dir, &mut out),
                EngineKind::Pi => discover_pi(dir, &mut out),
                EngineKind::Codex => discover_codex(dir, &mut codex),
                EngineKind::Agy => {}
            }
        }
    }
    out.extend(under_their_roots(codex));
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}
