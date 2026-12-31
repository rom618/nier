use crate::util::said::{Said, said, shown};
use axum::http::StatusCode;
use crate::AppState;
use crate::config::Config;
use crate::db::options::{self as q, OptionRow};
use crate::db::topics as topics_q;
use crate::engine::EngineKind;
use crate::engine::claude_code::winsettings::rule_path;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap;
use crate::services::rule_texts::{self, Chosen, CodingRule, RepoChosen, Rule};
use crate::services::rules_repo::{Repo, RepoRule, engine_id};
use crate::services::rules_source::{self, Plugged};
use crate::services::stream::StreamMsg;
use crate::services::worker_spec::engine_label;
use serde::Serialize;
use utoipa::ToSchema;

/// The `options` group that keeps what the person chose.
const GROUP: &str = "rules";

const TOPIC_ORDER: u8 = 1;
const NEEDED_ORDER: u8 = 2;
const REPO_ORDER: u8 = 3;
/// Heads the id of a rule of the repository, so it cannot be one of Nier's.
const REPO_ID: &str = "repo-";
const HABIT_ORDER: u8 = 4;
const TITLE_CHARS: usize = 60;

#[derive(Debug, Clone, Copy, Serialize, ToSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ToldKind {
    Topic,
    Needed,
    Repo,
    Habit,
    Coding,
    /// A file an engine reads by itself.
    Outside,
}

/// Why this computer cannot follow a rule.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Unavailable {
    pub tag: String,
    pub why: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_said: Option<Said>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ToldRule {
    pub id: String,
    pub kind: ToldKind,
    pub title: String,
    /// The lower number wins; 0 has no rank.
    pub order: u8,
    pub from: String,
    /// Sent whatever the person does: it has no box.
    pub always: bool,
    pub on: bool,
    /// What a new conversation receives.
    pub text: String,
    pub bytes: usize,
    /// The one line beside the box of a coding rule.
    pub why: String,
    /// How the box of a coding rule starts in the list.
    pub tick: bool,
    pub depends: Vec<String>,
    pub unavailable: Option<Unavailable>,
    /// The shipped wording, when it is no longer the one the person accepted.
    pub new_text: Option<String>,
    /// The repository whose rule is sent instead.
    pub replaced_by: Option<String>,
    /// The engines concerned, when only some are.
    pub engines: Vec<String>,
    /// When the repository last changed the text of this rule.
    pub changed_at: Option<i64>,
    /// A rule of the company's repository.
    pub company: bool,
    /// The organisation's installer already gives this text to some engines.
    pub given: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RepoView {
    pub name: String,
    pub title: String,
    pub address: String,
    pub read_at: Option<i64>,
    pub set_by_config: bool,
    pub company: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ToldRules {
    pub rules: Vec<ToldRule>,
    pub repo: Option<RepoView>,
}

async fn saved(state: &AppState) -> ServiceResult<Vec<OptionRow>> {
    Ok(q::list(&state.pool, GROUP).await?)
}

fn row<'a>(saved: &'a [OptionRow], id: &str) -> Option<&'a OptionRow> {
    saved.iter().find(|row| row.id == id)
}

fn ticked(saved: &[OptionRow], id: &str) -> Option<bool> {
    row(saved, id).and_then(|row| row.ticked)
}

pub fn unavailable(config: &Config, rule: &Rule) -> Option<Unavailable> {
    let (tag, why) = match rule.needs.as_deref()? {
        rule_texts::NEEDS_PICTURES if config.capture && config.capture_here => return None,
        rule_texts::NEEDS_PICTURES => (shown!("no pictures here"), shown!("Nier's picture tool is off on this computer (NIER_CAPTURE)")),
        _ => (shown!("choose the models first"), shown!("Nier does not use a model for each job yet")),
    };
    Some(Unavailable { tag: tag.into(), why: why.into(), why_said: None })
}

/// The accepted wording of a chosen coding rule.
fn accepted(config: &Config, saved: &[OptionRow], rule: &Rule) -> Option<String> {
    let row = row(saved, &rule.id).filter(|row| row.ticked == Some(true) && unavailable(config, rule).is_none())?;
    Some(row.value.clone().unwrap_or_else(|| rule.text.into()))
}

fn group(repo: &Repo) -> String {
    format!("repo:{}", repo.name)
}

/// What the person chose of the repository's rules; nothing is saved under a repository that could not be read.
async fn repo_saved(state: &AppState, repo: &Repo) -> ServiceResult<Vec<OptionRow>> {
    Ok(q::list(&state.pool, &group(repo)).await?)
}

fn repo_unavailable(rule: &RepoRule) -> Option<Unavailable> {
    let (tag, why) = match &rule.value {
        Some(setting) => (shown!("needs a setting"), said!("This version of Nier does not know the setting {setting}", setting = setting)),
        None if !rule.runs_here() => (shown!("not on this system"), said!("Only for {systems}", systems = rule.os.join(", "))),
        None => return None,
    };
    Some(Unavailable { tag: tag.into(), why: why.text.clone(), why_said: Some(why) })
}

/// A company rule has no off box; one it only proposes is still the person's choice.
fn held(repo: &Repo, rule: &RepoRule) -> bool {
    repo.company && !rule.proposed
}

/// Plugging a repository in is the agreement: its rules are on, except those it only proposes.
fn repo_on(repo: &Repo, saved: &[OptionRow], rule: &RepoRule) -> bool {
    repo_unavailable(rule).is_none() && (held(repo, rule) || ticked(saved, &rule.id).unwrap_or(!rule.proposed))
}

/// The rules of the repository a conversation of this engine is under: what is sent and what the screen says both come from here.
fn applies<'a>(repo: &'a Repo, saved: &[OptionRow], engine: &str, chat: bool) -> Vec<&'a RepoRule> {
    repo.rules.iter().filter(|r| repo_on(repo, saved, r) && r.on_engine(engine) && if chat { r.chat } else { r.main || r.subagents }).collect()
}

/// Whether a habit or coding rule is not sent, because a rule of the repository says so or says the same.
fn stands_for(by: &[&RepoRule], id: &str, text: &str) -> bool {
    by.iter().any(|r| r.replaces.as_deref() == Some(id) || r.text == text)
}

/// The rules Nier itself sends: not those the engine already has, and one text once.
fn sent<'a>(repo: &Repo, by: &[&'a RepoRule], engine: &str) -> Vec<&'a RepoRule> {
    let given = repo.loaded_by.iter().any(|name| engine_id(name) == engine);
    let new = by.iter().enumerate().filter(|(at, r)| !given && !by[..*at].iter().any(|before| before.text == r.text));
    new.map(|(_, r)| *r).collect()
}

fn told(repo: &Repo, by: &[&RepoRule], engine: &str) -> Option<RepoChosen> {
    let rules = sent(repo, by, engine).iter().map(|r| CodingRule { title: r.title.clone(), text: r.text.clone(), subagents: r.subagents }).collect();
    (!by.is_empty()).then(|| RepoChosen { name: repo.name.clone(), title: repo.title.clone(), company: repo.company, rules })
}

/// What the next conversation of this engine is told.
pub async fn chosen(state: &AppState, engine: &str, chat: bool) -> ServiceResult<Chosen> {
    let saved = saved(state).await?;
    let (repo, theirs) = match rules_source::current(state).await? {
        Some(Plugged { repo, .. }) => {
            let ticks = repo_saved(state, &repo).await?;
            (repo, ticks)
        }
        None => (Repo::default(), Vec::new()),
    };
    let by = applies(&repo, &theirs, engine, chat);
    let off = rule_texts::habits().iter().filter(|r| ticked(&saved, &r.id) == Some(false) || stands_for(&by, &r.id, r.text)).map(|r| r.id.clone()).collect();
    let mine = rule_texts::coding().iter().filter(|_| !chat);
    let coding = mine.filter_map(|r| accepted(&state.config, &saved, r).filter(|text| !stands_for(&by, &r.id, text)).map(|text| CodingRule { title: r.title.clone(), text, subagents: r.subagents })).collect();
    Ok(Chosen { off, repo: told(&repo, &by, engine), coding })
}

/// The permissions that let an agent open the pages its repository rules name, and nothing else.
pub async fn page_reads(state: &AppState, engine: &str, chat: bool) -> ServiceResult<Vec<String>> {
    let repo = rules_source::last_read(state).await?;
    let ticks = repo_saved(state, &repo).await?;
    let by = applies(&repo, &ticks, engine, chat);
    Ok(sent(&repo, &by, engine).iter().filter_map(|r| r.pages.as_ref()).map(|folder| format!("Read({}/**)", rule_path(&folder.to_string_lossy()))).collect())
}

fn view_of(id: &str, kind: ToldKind, title: &str, order: u8, from: String, text: String) -> ToldRule {
    ToldRule { id: id.into(), kind, title: title.into(), order, from, always: true, on: true, bytes: text.len(), text, why: String::new(), tick: false, depends: Vec::new(), unavailable: None, new_text: None, replaced_by: None, engines: Vec::new(), changed_at: None, company: false, given: false }
}

/// A topic's notes are its own rules; the first line names them.
async fn topic_rules(state: &AppState) -> ServiceResult<Vec<ToldRule>> {
    let mut rules = Vec::new();
    for topic in topics_q::list_topics(&state.pool).await? {
        let Some(notes) = topic.notes.as_deref().map(str::trim).filter(|n| !n.is_empty()) else { continue };
        if topic.state == "archived" {
            continue;
        }
        let title = notes.lines().map(|line| line.trim_start_matches(['#', '-', '*', ' '])).find(|line| !line.is_empty()).unwrap_or("Notes");
        let title: String = title.chars().take(TITLE_CHARS).collect();
        rules.push(view_of(&format!("topic-{}", topic.id), ToldKind::Topic, &title, TOPIC_ORDER, format!("Topic {}", topic.name), bootstrap::sent_notes(notes)));
    }
    Ok(rules)
}

fn habit_view(saved: &[OptionRow], rule: &Rule) -> ToldRule {
    let mut view = view_of(&rule.id, ToldKind::Habit, &rule.title, HABIT_ORDER, shown!("Nier, habit").into(), rule.text.into());
    view.always = false;
    view.on = ticked(saved, &rule.id) != Some(false);
    view
}

fn coding_view(config: &Config, saved: &[OptionRow], rule: &Rule) -> ToldRule {
    let accepted = accepted(config, saved, rule);
    let new_text = accepted.as_deref().filter(|text| *text != rule.text).map(|_| rule.text.to_string());
    let text = accepted.clone().unwrap_or_else(|| rule.text.into());
    let mut view = view_of(&rule.id, ToldKind::Coding, &rule.title, HABIT_ORDER, shown!("Nier, coding").into(), text);
    view.always = false;
    view.on = accepted.is_some();
    view.why = rule.why.clone();
    view.tick = rule.tick;
    view.depends = rule.depends.clone();
    view.unavailable = unavailable(config, rule);
    view.new_text = new_text;
    view
}

fn repo_view(saved: &[OptionRow], plugged: &Plugged, rule: &RepoRule) -> ToldRule {
    let kind = if rule.proposed { ToldKind::Coding } else { ToldKind::Repo };
    let mut view = view_of(&format!("{REPO_ID}{}", rule.id), kind, &rule.title, REPO_ORDER, plugged.repo.name.clone(), rule.text.clone());
    view.always = held(&plugged.repo, rule);
    view.on = repo_on(&plugged.repo, saved, rule);
    view.company = plugged.repo.company;
    view.given = !plugged.repo.loaded_by.is_empty();
    view.why = rule.why.clone();
    view.tick = rule.tick;
    view.unavailable = repo_unavailable(rule);
    view.engines = only(|engine| rule.on_engine(engine));
    view.changed_at = plugged.changed.get(&rule.id).copied();
    view
}

fn outside_views(config: &Config) -> impl Iterator<Item = ToldRule> {
    config.outside_rules.iter().filter(|(_, path)| path.is_file()).enumerate().map(|(at, (title, path))| {
        let mut view = view_of(&format!("outside-{at}"), ToldKind::Outside, title, 0, shown!("Outside Nier").into(), format!("{}\n{}", path.display(), shown!("The engine reads it by itself, so Nier cannot rank it.")));
        view.bytes = 0;
        view
    })
}

/// The names of the engines concerned; none when all of them are.
fn only(concerned: impl Fn(&str) -> bool) -> Vec<String> {
    let some: Vec<EngineKind> = EngineKind::ALL.into_iter().filter(|e| concerned(e.id())).collect();
    if some.len() == EngineKind::ALL.len() { Vec::new() } else { some.iter().map(|e| engine_label(e.id()).to_string()).collect() }
}

/// Marks the habits and coding rules the repository's own rules are sent instead of.
fn replace(rules: &mut [ToldRule], saved: &[OptionRow], repo: &Repo) {
    let nier = |v: &&mut ToldRule| matches!(v.kind, ToldKind::Habit | ToldKind::Coding) && !v.id.starts_with(REPO_ID);
    for view in rules.iter_mut().filter(nier) {
        let replaced = |engine: &str| stands_for(&applies(repo, saved, engine, false), &view.id, &view.text);
        if !EngineKind::ALL.iter().any(|e| replaced(e.id())) {
            continue;
        }
        let engines = only(replaced);
        view.on = view.on && !engines.is_empty();
        view.engines = engines;
        view.replaced_by = Some(repo.name.clone());
    }
}

pub async fn view(state: &AppState) -> ServiceResult<ToldRules> {
    let saved = saved(state).await?;
    let plugged = rules_source::current(state).await?;
    let theirs = match &plugged {
        Some(p) => repo_saved(state, &p.repo).await?,
        None => Vec::new(),
    };
    let first = |p: &Plugged| EngineKind::ALL.iter().find_map(|e| told(&p.repo, &applies(&p.repo, &theirs, e.id(), false), e.id()));
    let told = Chosen { repo: plugged.as_ref().and_then(first), ..Chosen::default() };
    let mut rules = topic_rules(state).await?;
    for (id, title, text) in bootstrap::needed_texts(&told) {
        rules.push(view_of(id, ToldKind::Needed, title, NEEDED_ORDER, shown!("Nier, needed").into(), text));
    }
    if let Some(p) = &plugged {
        rules.extend(p.repo.rules.iter().map(|r| repo_view(&theirs, p, r)));
    }
    rules.extend(rule_texts::habits().iter().map(|r| habit_view(&saved, r)));
    rules.extend(rule_texts::coding().iter().map(|r| coding_view(&state.config, &saved, r)));
    if let Some(p) = &plugged {
        replace(&mut rules, &theirs, &p.repo);
    }
    rules.extend(outside_views(&state.config));
    let repo = plugged.map(|p| RepoView { name: p.repo.name, title: p.repo.title, address: p.address, read_at: p.read_at, set_by_config: p.set_by_config, company: p.repo.company, error: p.error });
    Ok(ToldRules { rules, repo })
}

async fn set_repo(state: &AppState, id: &str, on: bool) -> ServiceResult<()> {
    let repo = rules_source::current(state).await?.ok_or(ServiceError::NotFound)?.repo;
    let rule = repo.rules.iter().find(|r| r.id == id).ok_or(ServiceError::NotFound)?;
    if !on && held(&repo, rule) {
        return Err(ServiceError::BadRequest(shown!("Your company's rules have no off box").into()));
    }
    if on && let Some(why) = repo_unavailable(rule).and_then(|u| u.why_said) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, why));
    }
    q::save(&state.pool, &group(&repo), id, Some(on), None).await?;
    Ok(())
}

/// Once one coding rule is chosen or refused, the others are seen too: a rule without a row is a new one.
async fn mark_coding_seen(state: &AppState) -> ServiceResult<()> {
    let saved = saved(state).await?;
    for rule in rule_texts::coding().iter().filter(|r| row(&saved, &r.id).is_none()) {
        q::save(&state.pool, GROUP, &rule.id, Some(false), None).await?;
    }
    Ok(())
}

/// Turns a coding rule on with what it depends on, or off with what depends on it.
pub async fn set_coding(state: &AppState, rule: &Rule, on: bool) -> ServiceResult<()> {
    if on && let Some(why) = unavailable(&state.config, rule) {
        return Err(ServiceError::BadRequest(why.why));
    }
    mark_coding_seen(state).await?;
    let saved = saved(state).await?;
    if on {
        let missing = rule_texts::coding().iter().filter(|r| rule.depends.contains(&r.id) && ticked(&saved, &r.id) != Some(true));
        for r in missing.chain([rule]) {
            q::save(&state.pool, GROUP, &r.id, Some(true), Some(r.text)).await?;
        }
    } else {
        for r in rule_texts::coding().iter().filter(|r| r.depends.contains(&rule.id)).chain([rule]) {
            q::save(&state.pool, GROUP, &r.id, Some(false), None).await?;
        }
    }
    Ok(())
}

pub async fn set(state: &AppState, id: &str, on: bool) -> ServiceResult<ToldRules> {
    if let Some(theirs) = id.strip_prefix(REPO_ID) {
        set_repo(state, theirs, on).await?;
    } else if let Some(rule) = rule_texts::coding().iter().find(|r| r.id == id) {
        set_coding(state, rule, on).await?;
    } else if rule_texts::habits().iter().any(|r| r.id == id) {
        q::save(&state.pool, GROUP, id, Some(on), None).await?;
    } else {
        return Err(ServiceError::NotFound);
    }
    state.bus.send(StreamMsg::Rules);
    view(state).await
}

/// The coding rules the repository proposes that are ticked, with where they are saved.
async fn repo_coding_on(state: &AppState) -> ServiceResult<(String, Vec<String>)> {
    let Some(Plugged { repo, .. }) = rules_source::current(state).await? else { return Ok((String::new(), Vec::new())) };
    let saved = repo_saved(state, &repo).await?;
    Ok((group(&repo), repo.rules.iter().filter(|r| r.proposed && repo_on(&repo, &saved, r)).map(|r| r.id.clone()).collect()))
}

/// Whether the person chose at least one coding rule.
pub async fn coding_on(state: &AppState) -> ServiceResult<bool> {
    let saved = saved(state).await?;
    Ok(rule_texts::coding().iter().any(|r| ticked(&saved, &r.id) == Some(true)) || !repo_coding_on(state).await?.1.is_empty())
}

/// The coding rules this person has never been shown, for someone who uses some.
pub async fn new_coding(state: &AppState) -> ServiceResult<Vec<&'static Rule>> {
    let saved = saved(state).await?;
    if !rule_texts::coding().iter().any(|r| ticked(&saved, &r.id) == Some(true)) {
        return Ok(Vec::new());
    }
    Ok(rule_texts::coding().iter().filter(|r| row(&saved, &r.id).is_none()).collect())
}

pub async fn coding_off(state: &AppState) -> ServiceResult<()> {
    let saved = saved(state).await?;
    for rule in rule_texts::coding().iter().filter(|r| ticked(&saved, &r.id) == Some(true)) {
        q::save(&state.pool, GROUP, &rule.id, Some(false), None).await?;
    }
    let (theirs, ids) = repo_coding_on(state).await?;
    for id in ids {
        q::save(&state.pool, &theirs, &id, Some(false), None).await?;
    }
    state.bus.send(StreamMsg::Rules);
    Ok(())
}
