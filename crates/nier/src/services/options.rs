use crate::AppState;
use crate::config::{Config, UsageConfig};
use crate::db::options::{self as q, OptionRow};
use crate::engine::{EngineKind, profile};
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use utoipa::ToSchema;

const FORM: &str = "";
const WARMING: &str = "warming";
const WARMING_WITH_SOURCE: &str = "Keeps a paused conversation ready for up to 5 hours; uses a little quota, never when your limits are high or unknown";

#[derive(Clone, Copy)]
enum Feature {
    AutoItems,
    Engine(EngineKind),
    Usage,
    Notifications,
    Warming,
    Phone,
}

struct Entry {
    id: &'static str,
    group: &'static str,
    name: &'static str,
    description: &'static str,
    feature: Feature,
}

/// Only what exists is listed: a part built later enters here and is then new to every computer.
static ENTRIES: [Entry; 8] = [
    Entry { id: "auto-items", group: "Knowledge", name: "Automatic items", description: "What a reply asks of you is added to your list", feature: Feature::AutoItems },
    Entry { id: EngineKind::Codex.id(), group: "Engines", name: "Codex", description: "Run conversations with Codex", feature: Feature::Engine(EngineKind::Codex) },
    Entry { id: "antigravity", group: "Engines", name: "Antigravity", description: "Run conversations with Antigravity", feature: Feature::Engine(EngineKind::Agy) },
    Entry { id: EngineKind::Pi.id(), group: "Engines", name: EngineKind::Pi.id(), description: "Run conversations with pi", feature: Feature::Engine(EngineKind::Pi) },
    Entry { id: "usage", group: "Usage", name: "Usage bar and Stats", description: "How much of your quota is used", feature: Feature::Usage },
    Entry { id: "notifications", group: "Comfort", name: "Desktop notifications", description: "A notice when a topic needs you or a reply stays unread", feature: Feature::Notifications },
    Entry { id: WARMING, group: "Comfort", name: "Keep conversations warm", description: "Keeps a paused conversation ready for up to 2 hours; uses a little quota, never when your limits are high or unknown", feature: Feature::Warming },
    Entry { id: "phone", group: "Access", name: "Phone access", description: "A read-only view of your topics from a phone", feature: Feature::Phone },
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
    /// The server reads the saved choice, so it can be switched; desktop notifications are applied by the app.
    pub applies: bool,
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
        Feature::Phone => Start::same(config.extra_http_addr.is_some() || config.mirror_config_path.is_file()),
    }
}

fn unavailable(config: &Config, feature: Feature) -> Option<String> {
    match feature {
        Feature::Engine(kind) => profile::refusal(config, kind.id()),
        _ => None,
    }
}

fn option_view(config: &Config, entry: &Entry, saved: Option<&OptionRow>, existing: bool) -> OptionView {
    let start = start(config, entry.feature);
    let unavailable = unavailable(config, entry.feature);
    let ticked = match unavailable {
        Some(_) => Some(false),
        None => saved.and_then(|row| row.ticked).or(if existing { start.existing } else { Some(start.new) }),
    };
    OptionView {
        id: entry.id.into(),
        group: entry.group.into(),
        name: entry.name.into(),
        description: match entry.feature {
            Feature::Warming if config.usage != UsageConfig::None => WARMING_WITH_SOURCE.into(),
            _ => entry.description.into(),
        },
        default: start.new,
        ticked,
        shown: saved.is_some_and(|row| row.shown),
        unavailable,
        applies: matches!(entry.feature, Feature::Warming),
    }
}

/// Reads the "Keep conversations warm" choice for the warmer: on until the person unticks it.
pub async fn load_warming(state: &AppState) {
    if let Ok(saved) = q::list(&state.pool, FORM).await {
        let off = saved.iter().any(|row| row.id == WARMING && row.ticked == Some(false));
        state.accounts.warming_off.store(off, std::sync::atomic::Ordering::Relaxed);
    }
}

pub async fn view(state: &AppState) -> ServiceResult<OptionsView> {
    let existing = q::existing_install(&state.pool).await?;
    let saved = q::list(&state.pool, FORM).await?;
    let options = ENTRIES.iter().map(|entry| option_view(&state.config, entry, saved.iter().find(|row| row.id == entry.id), existing)).collect();
    Ok(OptionsView { options })
}

pub async fn save(state: &AppState, id: &str, ticked: Option<bool>) -> ServiceResult<OptionsView> {
    let entry = ENTRIES.iter().find(|entry| entry.id == id).ok_or(ServiceError::NotFound)?;
    if ticked == Some(true)
        && let Some(why) = unavailable(&state.config, entry.feature)
    {
        return Err(ServiceError::BadRequest(why));
    }
    q::save(&state.pool, FORM, entry.id, ticked, None).await?;
    load_warming(state).await;
    view(state).await
}
