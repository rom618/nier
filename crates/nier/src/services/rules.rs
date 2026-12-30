use crate::AppState;
use crate::config::Config;
use crate::db::options::{self as q, OptionRow};
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap;
use crate::services::rule_texts::{self, Chosen, CodingRule, Rule};
use serde::Serialize;
use utoipa::ToSchema;

/// The `options` group that keeps what the person chose.
const GROUP: &str = "rules";

const TOPIC_ORDER: u8 = 1;
const NEEDED_ORDER: u8 = 2;
const HABIT_ORDER: u8 = 4;
const TITLE_CHARS: usize = 60;

#[derive(Debug, Clone, Copy, Serialize, ToSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ToldKind {
    Topic,
    Needed,
    Habit,
    Coding,
}

/// Why this computer cannot follow a rule.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Unavailable {
    pub tag: String,
    pub why: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ToldRule {
    pub id: String,
    pub kind: ToldKind,
    pub title: String,
    /// The lower number wins.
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
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ToldRules {
    pub rules: Vec<ToldRule>,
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
        rule_texts::NEEDS_PICTURES => ("no pictures here", "Nier's picture tool is off on this computer (NIER_CAPTURE)"),
        _ => ("choose the models first", "Nier does not use a model for each job yet"),
    };
    Some(Unavailable { tag: tag.into(), why: why.into() })
}

/// The accepted wording of a chosen coding rule.
fn accepted(config: &Config, saved: &[OptionRow], rule: &Rule) -> Option<String> {
    let row = row(saved, &rule.id).filter(|row| row.ticked == Some(true) && unavailable(config, rule).is_none())?;
    Some(row.value.clone().unwrap_or_else(|| rule.text.into()))
}

/// What the next conversation is told.
pub async fn chosen(state: &AppState) -> ServiceResult<Chosen> {
    let saved = saved(state).await?;
    let off = rule_texts::habits().iter().filter(|r| ticked(&saved, &r.id) == Some(false)).map(|r| r.id.clone()).collect();
    let coding = rule_texts::coding().iter().filter_map(|r| accepted(&state.config, &saved, r).map(|text| CodingRule { title: r.title.clone(), text, subagents: r.subagents })).collect();
    Ok(Chosen { off, coding })
}

fn view_of(id: &str, kind: ToldKind, title: &str, order: u8, from: String, text: String) -> ToldRule {
    ToldRule { id: id.into(), kind, title: title.into(), order, from, always: true, on: true, bytes: text.len(), text, why: String::new(), tick: false, depends: Vec::new(), unavailable: None, new_text: None }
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
    let mut view = view_of(&rule.id, ToldKind::Habit, &rule.title, HABIT_ORDER, "Nier, habit".into(), rule.text.into());
    view.always = false;
    view.on = ticked(saved, &rule.id) != Some(false);
    view
}

fn coding_view(config: &Config, saved: &[OptionRow], rule: &Rule) -> ToldRule {
    let accepted = accepted(config, saved, rule);
    let new_text = accepted.as_deref().filter(|text| *text != rule.text).map(|_| rule.text.to_string());
    let text = accepted.clone().unwrap_or_else(|| rule.text.into());
    let mut view = view_of(&rule.id, ToldKind::Coding, &rule.title, HABIT_ORDER, "Nier, coding".into(), text);
    view.always = false;
    view.on = accepted.is_some();
    view.why = rule.why.clone();
    view.tick = rule.tick;
    view.depends = rule.depends.clone();
    view.unavailable = unavailable(config, rule);
    view.new_text = new_text;
    view
}

pub async fn view(state: &AppState) -> ServiceResult<ToldRules> {
    let saved = saved(state).await?;
    let mut rules = topic_rules(state).await?;
    for (id, title, text) in bootstrap::needed_texts() {
        rules.push(view_of(id, ToldKind::Needed, title, NEEDED_ORDER, "Nier, needed".into(), text));
    }
    rules.extend(rule_texts::habits().iter().map(|r| habit_view(&saved, r)));
    rules.extend(rule_texts::coding().iter().map(|r| coding_view(&state.config, &saved, r)));
    Ok(ToldRules { rules })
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
    if let Some(rule) = rule_texts::coding().iter().find(|r| r.id == id) {
        set_coding(state, rule, on).await?;
    } else if rule_texts::habits().iter().any(|r| r.id == id) {
        q::save(&state.pool, GROUP, id, Some(on), None).await?;
    } else {
        return Err(ServiceError::NotFound);
    }
    view(state).await
}

/// Whether the person chose at least one coding rule.
pub async fn coding_on(state: &AppState) -> ServiceResult<bool> {
    let saved = saved(state).await?;
    Ok(rule_texts::coding().iter().any(|r| ticked(&saved, &r.id) == Some(true)))
}

/// The coding rules this person has never been shown, for someone who uses some.
pub async fn new_coding(state: &AppState) -> ServiceResult<Vec<&'static Rule>> {
    if !coding_on(state).await? {
        return Ok(Vec::new());
    }
    let saved = saved(state).await?;
    Ok(rule_texts::coding().iter().filter(|r| row(&saved, &r.id).is_none()).collect())
}

pub async fn coding_off(state: &AppState) -> ServiceResult<()> {
    let saved = saved(state).await?;
    for rule in rule_texts::coding().iter().filter(|r| ticked(&saved, &r.id) == Some(true)) {
        q::save(&state.pool, GROUP, &rule.id, Some(false), None).await?;
    }
    Ok(())
}
