use crate::engine::EngineKind;
use crate::engine::profile::{family_of, profile};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Never,
    FirstTime,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskFor {
    OtherFamily,
    Listed,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    pub engine: EngineKind,
    pub model: String,
    pub effort: Option<String>,
    pub purpose: String,
    pub ask: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRules {
    pub offer: Vec<EngineKind>,
    pub engines: Vec<EngineKind>,
    pub roles: Vec<Role>,
    pub only_listed: bool,
    pub ask: Ask,
    pub ask_for: AskFor,
    pub max: Option<usize>,
    pub max_per_conversation: Option<usize>,
    pub max_depth: u8,
    pub network: bool,
    pub guide: String,
    /// Agent type without its plug-in prefix, to the engine that really answers it.
    pub plugin_engines: BTreeMap<String, EngineKind>,
}

impl Default for AgentRules {
    fn default() -> Self {
        Self {
            offer: EngineKind::ALL.to_vec(),
            engines: EngineKind::ALL.to_vec(),
            roles: Vec::new(),
            only_listed: false,
            ask: Ask::FirstTime,
            ask_for: AskFor::Listed,
            max: None,
            max_per_conversation: None,
            max_depth: 1,
            network: true,
            guide: String::new(),
            plugin_engines: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    #[serde(default)]
    roles: BTreeMap<String, BTreeMap<String, RoleEntry>>,
    #[serde(default)]
    settings: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleEntry {
    model: String,
    effort: Option<String>,
    #[serde(default, rename = "for")]
    purpose: String,
    #[serde(default)]
    ask: bool,
}

fn engine(id: &str) -> Result<EngineKind, String> {
    EngineKind::parse(id).ok_or_else(|| format!("`{id}` is not an engine"))
}

fn read<T: DeserializeOwned>(name: &str, value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("setting `{name}`: {e}"))
}

fn engine_list(name: &str, value: Value) -> Result<Vec<EngineKind>, String> {
    read::<Vec<String>>(name, value)?.iter().map(|id| engine(id).map_err(|e| format!("setting `{name}`: {e}"))).collect()
}

fn engine_map(name: &str, value: Value) -> Result<BTreeMap<String, EngineKind>, String> {
    read::<BTreeMap<String, String>>(name, value)?.into_iter().map(|(agent, id)| engine(&id).map(|kind| (agent, kind)).map_err(|e| format!("setting `{name}`: {e}"))).collect()
}

fn set(rules: &mut AgentRules, name: &str, value: Value) -> Result<(), String> {
    match name {
        "subagents.offer" => rules.offer = engine_list(name, value)?,
        "subagents.engines" => rules.engines = engine_list(name, value)?,
        "subagents.max" => rules.max = read(name, value)?,
        "subagents.max_per_conversation" => rules.max_per_conversation = read(name, value)?,
        "subagents.max_depth" => {
            rules.max_depth = read(name, value)?;
            if !(1..=3).contains(&rules.max_depth) {
                return Err(format!("setting `{name}`: must be 1 to 3"));
            }
        }
        "subagents.ask" => rules.ask = read(name, value)?,
        "subagents.ask_for" => rules.ask_for = read(name, value)?,
        "subagents.only_listed" => rules.only_listed = read(name, value)?,
        "subagents.guide" => rules.guide = read(name, value)?,
        "subagents.network" => rules.network = read(name, value)?,
        "subagents.plugin_engines" => rules.plugin_engines = engine_map(name, value)?,
        _ => return Err(format!("unknown setting `{name}`")),
    }
    Ok(())
}

pub fn parse(json: &str) -> Result<AgentRules, String> {
    let file: RulesFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut rules = AgentRules::default();
    for (name, engines) in file.roles {
        for (id, entry) in engines {
            let engine = engine(&id).map_err(|e| format!("role `{name}`: {e}"))?;
            rules.roles.push(Role { name: name.clone(), engine, model: entry.model, effort: entry.effort, purpose: entry.purpose, ask: entry.ask });
        }
    }
    for (name, value) in file.settings {
        set(&mut rules, &name, value)?;
    }
    Ok(rules)
}

/// The rules of `NIER_AGENT_RULES_FILE`; without one, the defaults.
pub fn agent_rules_from(path: Option<&Path>) -> Result<AgentRules, String> {
    let Some(path) = path else { return Ok(AgentRules::default()) };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Need {
    Nothing,
    Agreement { family: String },
}

/// Whether the person must agree before this launch; `agreed` holds the families already agreed in the conversation.
pub fn need(rules: &AgentRules, parent_model: &str, engine: EngineKind, model: &str, agreed: &[String]) -> Need {
    let family = family_of(model);
    // A role also covers the longer names of its alias, so a full id cannot skip its question.
    let role_asks = rules.roles.iter().any(|r| r.ask && r.engine == engine && model.contains(&r.model));
    let asks = match rules.ask_for {
        AskFor::All => true,
        AskFor::OtherFamily => role_asks || family != family_of(parent_model),
        AskFor::Listed => role_asks,
    };
    let answered = match rules.ask {
        Ask::Never => true,
        Ask::FirstTime => agreed.iter().any(|a| a == family),
        Ask::Always => false,
    };
    if asks && !answered { Need::Agreement { family: family.to_string() } } else { Need::Nothing }
}

pub fn allowed(rules: &AgentRules, engine: EngineKind, model: &str) -> Result<(), String> {
    let label = profile(engine).label;
    if !rules.engines.contains(&engine) {
        return Err(format!("The settings do not allow {label} for sub-agents."));
    }
    if rules.only_listed && !rules.roles.iter().any(|r| r.engine == engine && r.model == model) {
        return Err(format!("The settings allow only models that have a role, and {model} on {label} has none."));
    }
    Ok(())
}

fn words_text(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `rest`, read away from a match, goes on with the same word; an apostrophe inside a word is part of it.
fn goes_on(mut rest: impl Iterator<Item = char>) -> bool {
    match rest.next() {
        Some('\'' | '\u{2019}') => rest.next().is_some_and(char::is_alphanumeric),
        first => first.is_some_and(char::is_alphanumeric),
    }
}

/// Whether `quote` is in one typed message as whole words, spaces and case ignored.
pub fn said(quote: &str, typed: &[String]) -> bool {
    let quote = words_text(quote);
    if !quote.chars().any(char::is_alphabetic) {
        return false;
    }
    let starts_in_word = quote.starts_with(char::is_alphanumeric);
    let ends_in_word = quote.ends_with(char::is_alphanumeric);
    typed.iter().map(|t| words_text(t)).any(|text| {
        text.char_indices().any(|(at, _)| {
            text[at..].starts_with(&quote) && !(starts_in_word && goes_on(text[..at].chars().rev())) && !(ends_in_word && goes_on(text[at + quote.len()..].chars()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
      "roles": {
        "code":   {"claude-code": {"model": "sonnet", "effort": "medium", "for": "well-specified changes"}},
        "review": {"codex": {"model": "gpt-example", "effort": "high", "for": "second opinion", "ask": true}}
      },
      "settings": {"subagents.ask": "always", "subagents.ask_for": "other_family"}
    }"#;

    fn rules(settings: &str) -> AgentRules {
        parse(&format!(r#"{{"settings": {settings}}}"#)).unwrap()
    }

    fn agreement(family: &str) -> Need {
        Need::Agreement { family: family.into() }
    }

    #[test]
    fn the_defaults_offer_every_engine_ask_nothing_allow_the_network_and_set_no_cap() {
        let d = AgentRules::default();
        assert_eq!((d.offer.as_slice(), d.engines.as_slice()), (&EngineKind::ALL[..], &EngineKind::ALL[..]));
        assert_eq!((d.max, d.max_per_conversation, d.max_depth), (None, None, 1));
        assert_eq!((d.ask, d.ask_for, d.only_listed, d.network), (Ask::FirstTime, AskFor::Listed, false, true));
        assert!(d.roles.is_empty() && d.guide.is_empty());
        assert_eq!(parse("{}").unwrap(), d);
        assert_eq!(agent_rules_from(None).unwrap(), d);
    }

    #[test]
    fn the_example_gives_its_roles_and_settings() {
        let r = parse(EXAMPLE).unwrap();
        assert_eq!(r.roles, [
            Role { name: "code".into(), engine: EngineKind::ClaudeCode, model: "sonnet".into(), effort: Some("medium".into()), purpose: "well-specified changes".into(), ask: false },
            Role { name: "review".into(), engine: EngineKind::Codex, model: "gpt-example".into(), effort: Some("high".into()), purpose: "second opinion".into(), ask: true },
        ]);
        assert_eq!((r.ask, r.ask_for, r.max, r.max_per_conversation), (Ask::Always, AskFor::OtherFamily, None, None));
    }

    #[test]
    fn every_setting_is_read() {
        let r = rules(r#"{"subagents.offer": [], "subagents.engines": ["codex"], "subagents.max": 7, "subagents.max_per_conversation": 2, "subagents.max_depth": 3, "subagents.only_listed": true, "subagents.guide": "g", "subagents.network": false, "subagents.ask": "never", "subagents.ask_for": "all", "subagents.plugin_engines": {"large": "agy"}}"#);
        assert_eq!((r.offer, r.engines, r.max, r.max_per_conversation, r.max_depth), (vec![], vec![EngineKind::Codex], Some(7), Some(2), 3));
        assert_eq!((r.only_listed, r.guide.as_str(), r.network, r.ask, r.ask_for), (true, "g", false, Ask::Never, AskFor::All));
        assert_eq!(r.plugin_engines, BTreeMap::from([("large".to_string(), EngineKind::Agy)]));
    }

    #[test]
    fn what_is_not_in_the_format_is_refused_by_name() {
        for (json, named) in [
            (r#"{"settings": {"subagents.maximum": 2}}"#, "unknown setting `subagents.maximum`"),
            (r#"{"settings": {"subagents.max_depth": 4}}"#, "subagents.max_depth"),
            (r#"{"settings": {"subagents.ask": "sometimes"}}"#, "subagents.ask"),
            (r#"{"settings": {"subagents.engines": ["nope"]}}"#, "`nope`"),
            (r#"{"settings": {"subagents.plugin_engines": {"large": "nope"}}}"#, "setting `subagents.plugin_engines`: `nope`"),
            (r#"{"roles": {"code": {"nope": {"model": "m"}}}}"#, "`nope`"),
            (r#"{"roles": {"code": {"codex": {"model": "m", "access": "full"}}}}"#, "access"),
            (r#"{"rights": {}}"#, "rights"),
        ] {
            let error = parse(json).unwrap_err();
            assert!(error.contains(named), "{json}: {error}");
        }
    }

    #[test]
    fn a_file_is_read_and_its_errors_name_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("rules.json");
        assert!(agent_rules_from(Some(&file)).unwrap_err().contains("rules.json"));
        std::fs::write(&file, EXAMPLE).unwrap();
        assert_eq!(agent_rules_from(Some(&file)).unwrap().roles.len(), 2);
        std::fs::write(&file, r#"{"settings": {"nope": 1}}"#).unwrap();
        let error = agent_rules_from(Some(&file)).unwrap_err();
        assert!(error.contains("rules.json") && error.contains("`nope`"), "{error}");
    }

    #[test]
    fn the_same_family_needs_nothing_and_another_one_an_agreement() {
        let first = rules(r#"{"subagents.ask_for": "other_family"}"#);
        assert_eq!(need(&AgentRules::default(), "opus", EngineKind::Codex, "gpt-example", &[]), Need::Nothing, "nothing is asked by default");
        let gpt = vec!["gpt".to_string()];
        assert_eq!(need(&first, "claude-opus-example", EngineKind::ClaudeCode, "sonnet", &[]), Need::Nothing);
        assert_eq!(need(&first, "opus", EngineKind::Codex, "gpt-example", &[]), agreement("gpt"));
        assert_eq!(need(&first, "opus", EngineKind::Codex, "gpt-example", &gpt), Need::Nothing);
        let always = rules(r#"{"subagents.ask": "always", "subagents.ask_for": "other_family"}"#);
        assert_eq!(need(&always, "opus", EngineKind::Codex, "gpt-example", &gpt), agreement("gpt"));
        assert_eq!(need(&always, "opus", EngineKind::ClaudeCode, "haiku", &[]), Need::Nothing);
        let never = rules(r#"{"subagents.ask": "never", "subagents.ask_for": "all"}"#);
        assert_eq!(need(&never, "opus", EngineKind::Codex, "gpt-example", &[]), Need::Nothing);
    }

    #[test]
    fn the_family_is_the_models_and_an_unknown_name_asks() {
        let d = rules(r#"{"subagents.ask_for": "other_family"}"#);
        assert_eq!(need(&d, "opus", EngineKind::Agy, "claude-sonnet-example", &[]), Need::Nothing);
        assert_eq!(need(&d, "gemini-example", EngineKind::Agy, "gemini-other", &[]), Need::Nothing);
        assert_eq!(need(&d, "opus", EngineKind::Codex, "zeta-example", &[]), agreement("zeta-example"));
        assert_eq!(need(&d, "", EngineKind::Codex, "gpt-example", &[]), agreement("gpt"));
    }

    #[test]
    fn what_is_asked_for_follows_ask_for_and_the_roles() {
        let with = |ask_for: &str| parse(&format!(r#"{{"roles": {{"hard": {{"claude-code": {{"model": "fable", "ask": true}}}}}}, "settings": {{"subagents.ask_for": "{ask_for}"}}}}"#)).unwrap();
        for ask_for in ["other_family", "listed"] {
            let r = with(ask_for);
            assert_eq!(need(&r, "opus", EngineKind::ClaudeCode, "fable", &[]), agreement("claude"), "{ask_for}");
            assert_eq!(need(&r, "opus", EngineKind::ClaudeCode, "claude-fable-example", &[]), agreement("claude"), "{ask_for}");
            assert_eq!(need(&r, "opus", EngineKind::ClaudeCode, "sonnet", &[]), Need::Nothing, "{ask_for}");
        }
        assert_eq!(need(&with("listed"), "opus", EngineKind::Codex, "gpt-example", &[]), Need::Nothing);
        assert_eq!(need(&with("all"), "opus", EngineKind::ClaudeCode, "sonnet", &[]), agreement("claude"));
    }

    #[test]
    fn allowed_follows_the_engines_and_the_listed_models() {
        let all = AgentRules::default();
        assert_eq!(allowed(&all, EngineKind::Codex, "gpt-example"), Ok(()));
        let some = rules(r#"{"subagents.engines": ["claude-code"]}"#);
        assert!(allowed(&some, EngineKind::Codex, "gpt-example").unwrap_err().contains("Codex"));
        let mut listed = parse(EXAMPLE).unwrap();
        listed.only_listed = true;
        assert_eq!(allowed(&listed, EngineKind::Codex, "gpt-example"), Ok(()));
        assert!(allowed(&listed, EngineKind::Codex, "gpt-other").unwrap_err().contains("gpt-other"));
        assert!(allowed(&listed, EngineKind::ClaudeCode, "gpt-example").is_err());
    }

    #[test]
    fn a_quote_counts_only_as_whole_words_of_a_typed_message() {
        let typed = vec!["I said yesterday:  Yes, use   gpt-example for the review.".to_string(), "you can't do that".to_string(), "Go".to_string()];
        for quote in ["yes, use gpt-example", "YES,\nuse", "go", "for the review.", "you can't"] {
            assert!(said(quote, &typed), "{quote}");
        }
        for quote in ["", "  ", "...", "yester", "day", "you can", "gpt-exam", "use gpt-other", "review. you"] {
            assert!(!said(quote, &typed), "{quote}");
        }
        assert!(!said("yes", &["yesterday".to_string()]));
    }
}
