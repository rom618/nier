use crate::util::said::{Said, shown};
use axum::http::StatusCode;
use crate::AppState;
use crate::config::{Config, UsageConfig};
use crate::db::options::{self as q, OptionRow};
use crate::engine::{EngineKind, profile};
use crate::error::{ServiceError, ServiceResult};
use crate::services::rule_texts::{self, Rule};
use crate::services::rules;
use crate::util::sync::lock;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use utoipa::ToSchema;

const FORM: &str = "";
const AUTO_ITEMS: &str = "auto-items";
const USAGE: &str = "usage";
const WARMING: &str = "warming";
const CODING: &str = "coding";
/// Heads the id of a coding rule asked about on its own, as one that came with an update.
const NEW_CODING: &str = "coding-";
const CODING_GROUP: &str = shown!("Work");
const WARMING_WITH_SOURCE: &str = "Keeps a paused conversation ready for up to 5 hours; uses a little quota, never when your limits are high or unknown";
const AT_ONCE: &str = shown!("applies at once");
const NEW_ONLY: &str = shown!("applies to new conversations, running ones go on");

#[derive(Clone, Copy)]
enum Feature {
    AutoItems,
    Engine(EngineKind),
    Usage,
    Notifications,
    Warming,
    Coding,
}

struct Entry {
    id: &'static str,
    group: &'static str,
    name: &'static str,
    description: &'static str,
    /// When a change takes effect, said after the description.
    when: &'static str,
    feature: Feature,
}

/// Only what exists is listed: a part built later enters here and is then new to every computer.
static ENTRIES: [Entry; 8] = [
    Entry { id: AUTO_ITEMS, group: shown!("Knowledge"), name: shown!("Automatic items"), description: shown!("What a reply asks of you is added to your list"), when: AT_ONCE, feature: Feature::AutoItems },
    Entry { id: EngineKind::Codex.id(), group: shown!("Engines"), name: "Codex", description: shown!("Run conversations with Codex"), when: NEW_ONLY, feature: Feature::Engine(EngineKind::Codex) },
    Entry { id: "antigravity", group: shown!("Engines"), name: "Antigravity", description: shown!("Run conversations with Antigravity"), when: NEW_ONLY, feature: Feature::Engine(EngineKind::Agy) },
    Entry { id: EngineKind::Pi.id(), group: shown!("Engines"), name: EngineKind::Pi.id(), description: shown!("Run conversations with pi"), when: NEW_ONLY, feature: Feature::Engine(EngineKind::Pi) },
    Entry { id: USAGE, group: shown!("Usage"), name: shown!("Usage bar and Stats"), description: shown!("How much of your quota is used"), when: AT_ONCE, feature: Feature::Usage },
    Entry { id: "notifications", group: shown!("Comfort"), name: shown!("Desktop notifications"), description: shown!("A notice when a topic needs you or a reply stays unread"), when: AT_ONCE, feature: Feature::Notifications },
    Entry { id: WARMING, group: shown!("Comfort"), name: shown!("Keep conversations warm"), description: shown!("Keeps a paused conversation ready for up to 2 hours; uses a little quota, never when your limits are high or unknown"), when: AT_ONCE, feature: Feature::Warming },
    Entry { id: CODING, group: CODING_GROUP, name: shown!("Coding"), description: shown!("Rules for coding work, chosen one by one"), when: NEW_ONLY, feature: Feature::Coding },
];

#[derive(Debug, Serialize, ToSchema)]
pub struct OptionView {
    pub id: String,
    pub group: String,
    pub name: String,
    pub description: String,
    /// What a new install starts with.
    pub default: bool,
    /// The saved choice, else what this computer does; null when only the app knows.
    pub ticked: Option<bool>,
    /// False until this computer's person has seen the option in a form.
    pub shown: bool,
    /// Why it cannot run here.
    pub unavailable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_said: Option<Said>,
    /// The environment setting that decides it, whatever is saved.
    pub set_by: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OptionsView {
    pub options: Vec<OptionView>,
}

struct Start {
    /// An install older than the options: exactly what it does today.
    existing: Option<bool>,
    new: bool,
}

impl Start {
    fn same(on: bool) -> Self {
        Self { existing: Some(on), new: on }
    }
}

fn start(config: &Config, feature: Feature) -> Start {
    match feature {
        Feature::AutoItems => Start::same(config.auto_items),
        Feature::Engine(kind) => Start::same(profile::refusal(config, kind.id()).is_none()),
        Feature::Usage => Start::same(true),
        // A preference of each app, which the server never sees.
        Feature::Notifications => Start { existing: None, new: true },
        Feature::Warming => Start::same(true),
        Feature::Coding => Start::same(false),
    }
}

fn unavailable(config: &Config, feature: Feature) -> Option<Said> {
    match feature {
        Feature::Engine(kind) => profile::refusal_said(config, kind.id()),
        _ => None,
    }
}

/// An environment setting wins over the saved choice.
fn set_by(config: &Config, feature: Feature) -> Option<&'static str> {
    (matches!(feature, Feature::Usage) && config.usage != UsageConfig::None).then_some("NIER_USAGE")
}

fn option_view(config: &Config, entry: &Entry, saved: Option<&OptionRow>, existing: bool) -> OptionView {
    let start = start(config, entry.feature);
    let unavailable = unavailable(config, entry.feature);
    let set_by = set_by(config, entry.feature);
    let ticked = match unavailable {
        Some(_) => Some(false),
        None if set_by.is_some() => Some(true),
        None => saved.and_then(|row| row.ticked).or(if existing { start.existing } else { Some(start.new) }),
    };
    let description = match entry.feature {
        Feature::Warming if config.usage != UsageConfig::None => WARMING_WITH_SOURCE,
        _ => entry.description,
    };
    OptionView {
        id: entry.id.into(),
        group: entry.group.into(),
        name: entry.name.into(),
        description: match set_by.is_some() || unavailable.is_some() {
            true => description.into(),
            false => format!("{description}; {}", entry.when),
        },
        default: start.new,
        ticked,
        shown: saved.is_some_and(|row| row.shown),
        unavailable: unavailable.as_ref().map(|u| u.text.clone()),
        unavailable_said: unavailable,
        set_by: set_by.map(Into::into),
    }
}

/// The saved ticks, for the parts that apply them.
#[derive(Default)]
pub struct Choices(Mutex<HashMap<String, bool>>);

impl Choices {
    fn get(&self, id: &str) -> Option<bool> {
        lock(&self.0).get(id).copied()
    }
}

pub async fn load(state: &AppState) {
    if let Ok(saved) = q::list(&state.pool, FORM).await {
        *lock(&state.choices.0) = saved.into_iter().filter_map(|row| Some((row.id, row.ticked?))).collect();
    }
}

pub fn auto_items_on(state: &AppState) -> bool {
    state.choices.get(AUTO_ITEMS).unwrap_or(state.config.auto_items)
}

/// The option's name when the person unticked this engine.
pub fn engine_off(state: &AppState, engine: &str) -> Option<&'static str> {
    let entry = ENTRIES.iter().find(|entry| matches!(entry.feature, Feature::Engine(kind) if kind.id() == engine))?;
    (state.choices.get(entry.id) == Some(false)).then_some(entry.name)
}

/// An engine this platform cannot run at all is not a choice to offer.
fn listed(config: &Config, feature: Feature) -> bool {
    match feature {
        Feature::Engine(kind) => profile::available(config, kind),
        _ => true,
    }
}

pub fn usage_off(state: &AppState) -> bool {
    set_by(&state.config, Feature::Usage).is_none() && state.choices.get(USAGE) == Some(false)
}

pub fn warming_on(state: &AppState) -> bool {
    state.choices.get(WARMING) != Some(false)
}

pub async fn view(state: &AppState) -> ServiceResult<OptionsView> {
    let existing = q::existing_install(&state.pool).await?;
    let saved = q::list(&state.pool, FORM).await?;
    let mut options: Vec<OptionView> = ENTRIES.iter().filter(|entry| listed(&state.config, entry.feature)).map(|entry| option_view(&state.config, entry, saved.iter().find(|row| row.id == entry.id), existing)).collect();
    // Coding is on when a rule is chosen: nothing of it is stored here.
    let coding = rules::coding_on(state).await?;
    options.iter_mut().filter(|o| o.id == CODING).for_each(|o| o.ticked = Some(coding));
    options.extend(rules::new_coding(state).await?.into_iter().map(|rule| new_rule_view(&state.config, rule)));
    Ok(OptionsView { options })
}

fn new_rule_view(config: &Config, rule: &Rule) -> OptionView {
    let unavailable = rules::unavailable(config, rule).map(|u| u.why);
    OptionView { id: format!("{NEW_CODING}{}", rule.id), group: CODING_GROUP.into(), name: rule.title.clone(), description: rule.why.clone(), default: false, ticked: Some(false), shown: false, unavailable, unavailable_said: None, set_by: None }
}

pub async fn save(state: &AppState, id: &str, ticked: Option<bool>) -> ServiceResult<OptionsView> {
    if let Some(rule) = id.strip_prefix(NEW_CODING).and_then(|id| rule_texts::coding().iter().find(|r| r.id == id)) {
        rules::set_coding(state, rule, ticked == Some(true)).await?;
        return view(state).await;
    }
    let entry = ENTRIES.iter().find(|entry| entry.id == id).ok_or(ServiceError::NotFound)?;
    if ticked == Some(true)
        && let Some(why) = unavailable(&state.config, entry.feature)
    {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, why));
    }
    let ticked = match entry.feature {
        Feature::Coding => {
            if ticked == Some(false) {
                rules::coding_off(state).await?;
            }
            None
        }
        _ => ticked,
    };
    q::save(&state.pool, FORM, entry.id, ticked, None).await?;
    load(state).await;
    view(state).await
}
