//! `nier.json`: what a repository offers, and the checks it must pass.

use super::{MANIFEST, Read, Repo, RepoRule, engine_id, files};
use crate::engine::EngineKind;
use crate::services::rule_texts;
use serde::Deserialize;
use std::path::{Path, PathBuf};

const FORMAT: u32 = 1;
const NAME_CHARS: usize = 40;
const TITLE_CHARS: usize = 80;
/// Folders and files of a Claude Code plugin or of git that Nier never reads.
const NOT_USED: [&str; 6] = ["hooks", "bin", ".mcp.json", "monitors", "skills", "updates"];
/// Parts of the format this version does not apply.
const NOT_YET: [&str; 4] = ["settings", "roles", "options", "updates"];

#[derive(Deserialize)]
struct Manifest {
    format: u32,
    name: String,
    title: Option<String>,
    #[serde(default)]
    company: bool,
    #[serde(default)]
    loaded_by: Vec<String>,
    #[serde(default)]
    rules: Vec<Entry>,
    #[serde(flatten)]
    rest: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    title: String,
    file: Option<String>,
    folder: Option<String>,
    text: Option<String>,
    mode: Option<String>,
    replaces: Option<String>,
    #[serde(default, rename = "for")]
    given_to: Vec<String>,
    #[serde(default)]
    engines: Vec<String>,
    #[serde(default)]
    os: Vec<String>,
    proposed: Option<String>,
    #[serde(default)]
    tick: bool,
    #[serde(default)]
    why: String,
    value: Option<String>,
}

fn short_id(id: &str, of: &str) -> Result<(), String> {
    let ok = !id.is_empty() && id.len() <= NAME_CHARS && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    ok.then_some(()).ok_or_else(|| format!("{of} \"{id}\": small letters, digits and - only, {NAME_CHARS} at most"))
}

fn one_line(text: &str, of: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains('\n') || text.chars().count() > TITLE_CHARS {
        return Err(format!("{of}: one line of at most {TITLE_CHARS} characters"));
    }
    files::visible(text, of)
}

fn engines_known(names: &[String], of: &str) -> Result<(), String> {
    let unknown = names.iter().find(|name| EngineKind::parse(engine_id(name)).is_none());
    unknown.map_or(Ok(()), |name| Err(format!("{of} names an engine Nier does not have: {name}")))
}

/// `nier/<id>` of a habit or a coding rule. What Nier needs to work cannot be replaced.
fn replaced(name: &str) -> Result<String, String> {
    let id = name.strip_prefix("nier/").unwrap_or(name);
    let known = rule_texts::habits().iter().chain(rule_texts::coding()).any(|r| r.id == id);
    known.then(|| id.to_string()).ok_or_else(|| format!("replaces \"{name}\": only a habit or a coding rule of Nier; how Nier works cannot be changed"))
}

struct Content {
    text: String,
    /// The number of pages, when it lists a folder.
    pages: Option<usize>,
    /// The folder of the pages the text only names.
    on_demand: Option<PathBuf>,
}

fn text_of(root: &Path, entry: &Entry) -> Result<Content, String> {
    let whole = |text| Content { text, pages: None, on_demand: None };
    match (&entry.file, &entry.folder, &entry.text) {
        (Some(file), None, None) => Ok(whole(files::text(root, file)?)),
        (None, None, Some(text)) => files::visible(text, &entry.id).map(|()| whole(text.clone())),
        (None, Some(folder), None) => {
            let pages = files::pages(root, folder)?;
            let (text, on_demand) = match entry.mode.as_deref() {
                Some("on-demand") => {
                    let lines: String = pages.iter().map(|p| format!("\n- {}: {} ({})", p.title, p.summary, p.path.display())).collect();
                    (format!("Open a page when the work needs it:{lines}"), Some(files::inside(root, folder.trim_end_matches('/'))?))
                }
                _ => (pages.iter().map(|p| p.text.trim()).collect::<Vec<_>>().join("\n\n"), None),
            };
            Ok(Content { text, pages: Some(pages.len()), on_demand })
        }
        _ => Err(format!("{}: one of file, folder or text", entry.id)),
    }
}

fn rule(root: &Path, entry: Entry) -> Result<RepoRule, String> {
    short_id(&entry.id, "rule")?;
    one_line(&entry.title, &format!("{}: title", entry.id))?;
    if !entry.why.is_empty() {
        one_line(&entry.why, &format!("{}: why", entry.id))?;
    }
    engines_known(&entry.engines, &format!("{}: engines", entry.id))?;
    let replaces = entry.replaces.as_deref().map(replaced).transpose()?;
    let Content { text, pages, on_demand } = text_of(root, &entry)?;
    let to = |who: &str| entry.given_to.iter().any(|t| t == who);
    let title = match pages {
        Some(1) => format!("{}, 1 page", entry.title),
        Some(n) => format!("{}, {n} pages", entry.title),
        None => entry.title.clone(),
    };
    Ok(RepoRule {
        main: to("main") || entry.given_to.is_empty(),
        subagents: to("subagents"),
        chat: to("chat"),
        title,
        text: text.trim().to_string(),
        replaces,
        proposed: entry.proposed.is_some(),
        id: entry.id,
        engines: entry.engines,
        os: entry.os,
        tick: entry.tick,
        why: entry.why,
        value: entry.value,
        pages: on_demand,
    })
}

fn manifest(root: &Path) -> Result<Manifest, String> {
    let text = files::text(root, MANIFEST)?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    if manifest.format != FORMAT {
        return Err(format!("{MANIFEST}: format {} is not known, this Nier reads format {FORMAT}", manifest.format));
    }
    short_id(&manifest.name, "name")?;
    one_line(manifest.title.as_deref().unwrap_or(&manifest.name), "title")?;
    engines_known(&manifest.loaded_by, &format!("{MANIFEST}: loaded_by"))?;
    Ok(manifest)
}

fn left_aside(root: &Path, rest: impl Iterator<Item = String>) -> Vec<String> {
    let folders = NOT_USED.iter().filter(|name| root.join(name).exists()).map(|name| {
        let slash = if root.join(name).is_dir() { "/" } else { "" };
        format!("{name}{slash}: not used by Nier")
    });
    folders.chain(rest.filter(|key| NOT_YET.contains(&key.as_str())).map(|key| format!("{MANIFEST} \"{key}\": not known by this version"))).collect()
}

pub fn read(root: &Path) -> Result<Read, Vec<String>> {
    let manifest = manifest(root).map_err(|e| vec![e])?;
    let (mut rules, mut problems): (Vec<RepoRule>, Vec<String>) = (Vec::new(), Vec::new());
    for entry in manifest.rules {
        match rule(root, entry) {
            Ok(rule) if rules.iter().any(|r| r.id == rule.id) => problems.push(format!("rule \"{}\" is listed twice", rule.id)),
            Ok(rule) => rules.push(rule),
            Err(why) => problems.push(why),
        }
    }
    let size: usize = rules.iter().map(|r| r.text.len()).sum();
    if size > files::TEXT_MAX_BYTES {
        problems.push(format!("the rules weigh {} KB together, over 32 KB", size.div_ceil(1024)));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let title = manifest.title.unwrap_or_else(|| manifest.name.clone());
    Ok(Read { left_aside: left_aside(root, manifest.rest.into_keys()), repo: Repo { name: manifest.name, title, company: manifest.company, loaded_by: manifest.loaded_by, rules } })
}
