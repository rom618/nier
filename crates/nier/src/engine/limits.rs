use super::EngineKind;
use super::profile::profile;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Work,
    Full,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Work => "work",
            Access::Full => "full",
        }
    }

    pub fn parse(word: &str) -> Option<Access> {
        [Access::Read, Access::Work, Access::Full].into_iter().find(|a| a.as_str() == word)
    }
}

/// What a sub-agent may do; a conversation has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub access: Access,
    pub network: bool,
    pub writable: Vec<PathBuf>,
    pub deny_read: Vec<PathBuf>,
}

/// Said after the only level an engine can take, when the conversation has not got it.
pub const CANNOT_GIVE: &str = ", which this conversation cannot give";

fn only_full(child: EngineKind) -> String {
    format!("{} cannot be limited: ask for full", profile(child).label)
}

/// Why an engine that Nier cannot limit takes no level below full.
pub fn unlimited(child: EngineKind) -> Option<String> {
    // agy's own permission settings let actions pass before Nier is asked, and its web search never asks.
    (child == EngineKind::Agy).then(|| only_full(child))
}

/// The highest access a child may have: full, except from a conversation in plan mode, which changes nothing.
pub fn ceiling(planning: bool, child: EngineKind) -> Result<Access, String> {
    match unlimited(child) {
        Some(only_full) if planning => Err(format!("{only_full}{CANNOT_GIVE}")),
        _ if planning => Ok(Access::Read),
        _ => Ok(Access::Full),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_child_may_have_full_access_unless_the_conversation_plans() {
        for child in EngineKind::ALL {
            assert_eq!(ceiling(false, child), Ok(Access::Full), "{child:?}");
        }
        for child in [EngineKind::ClaudeCode, EngineKind::Codex, EngineKind::Pi] {
            assert_eq!(ceiling(true, child), Ok(Access::Read), "{child:?}");
        }
        assert_eq!(ceiling(true, EngineKind::Agy), Err("Antigravity cannot be limited: ask for full, which this conversation cannot give".to_string()));
    }

    #[test]
    fn access_words_read_back() {
        for access in [Access::Read, Access::Work, Access::Full] {
            assert_eq!(Access::parse(access.as_str()), Some(access));
            assert_eq!(serde_json::to_value(access).unwrap(), serde_json::json!(access.as_str()));
        }
        assert_eq!(Access::parse("all"), None);
    }
}
