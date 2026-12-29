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

/// How much Nier checks the conversation that asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parent {
    Unchecked,
    Auto,
    Asking,
    Plan,
}

/// The highest access a child may have; `Err` says why there is none.
pub fn ceiling(parent: Parent, child: EngineKind) -> Result<Access, String> {
    match child {
        EngineKind::ClaudeCode if parent == Parent::Plan => Ok(Access::Read),
        EngineKind::ClaudeCode => Ok(Access::Full),
        EngineKind::Codex => Ok(match parent {
            Parent::Unchecked => Access::Full,
            Parent::Auto => Access::Work,
            Parent::Asking | Parent::Plan => Access::Read,
        }),
        EngineKind::Pi | EngineKind::Agy => Err(format!("{} cannot run as a sub-agent yet", profile(child).label)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineKind::{Agy, ClaudeCode, Codex, Pi};

    #[test]
    fn a_child_never_gets_more_than_its_parent_allows() {
        let table = [
            (Parent::Unchecked, Some(Access::Full), Some(Access::Full)),
            (Parent::Auto, Some(Access::Full), Some(Access::Work)),
            (Parent::Asking, Some(Access::Full), Some(Access::Read)),
            (Parent::Plan, Some(Access::Read), Some(Access::Read)),
        ];
        for (parent, claude, codex) in table {
            assert_eq!(ceiling(parent, ClaudeCode).ok(), claude, "{parent:?}");
            assert_eq!(ceiling(parent, Codex).ok(), codex, "{parent:?}");
            for (child, label) in [(Pi, "pi"), (Agy, "Antigravity")] {
                assert_eq!(ceiling(parent, child), Err(format!("{label} cannot run as a sub-agent yet")), "{parent:?}");
            }
        }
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
