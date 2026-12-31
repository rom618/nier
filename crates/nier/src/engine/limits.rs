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
    /// Full only under the administrator's profile; refused if the engine does not apply it.
    pub managed: bool,
}

/// How much Nier checks the conversation that asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parent {
    Unchecked,
    Auto,
    Asking,
    Plan,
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

/// The highest access a child may have; `Err` says why there is none.
pub fn ceiling(parent: Parent, child: EngineKind, managed: bool) -> Result<Access, String> {
    match child {
        EngineKind::ClaudeCode if parent == Parent::Plan => Ok(Access::Read),
        EngineKind::ClaudeCode => Ok(Access::Full),
        EngineKind::Codex => Ok(match parent {
            Parent::Unchecked => Access::Full,
            Parent::Auto => if managed { Access::Full } else { Access::Work },
            Parent::Asking | Parent::Plan => Access::Read,
        }),
        // pi has no sandbox and no way to limit writes: its reading tools only, or everything.
        EngineKind::Pi => Ok(if parent == Parent::Unchecked { Access::Full } else { Access::Read }),
        EngineKind::Agy if parent == Parent::Unchecked => Ok(Access::Full),
        EngineKind::Agy => Err(format!("{}{CANNOT_GIVE}", only_full(child))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineKind::{Agy, ClaudeCode, Codex, Pi};

    #[test]
    fn a_child_never_gets_more_than_its_parent_allows() {
        let table = [
            (Parent::Unchecked, Access::Full, Access::Full, Access::Full),
            (Parent::Auto, Access::Full, Access::Work, Access::Read),
            (Parent::Asking, Access::Full, Access::Read, Access::Read),
            (Parent::Plan, Access::Read, Access::Read, Access::Read),
        ];
        for (parent, claude, codex, pi) in table {
            for managed in [false, true] {
                let codex = if managed && parent == Parent::Auto { Access::Full } else { codex };
                assert_eq!(ceiling(parent, ClaudeCode, managed), Ok(claude), "{parent:?} {managed}");
                assert_eq!(ceiling(parent, Codex, managed), Ok(codex), "{parent:?} {managed}");
                assert_eq!(ceiling(parent, Pi, managed), Ok(pi), "{parent:?} {managed}");
                let agy = match parent {
                    Parent::Unchecked => Ok(Access::Full),
                    _ => Err("Antigravity cannot be limited: ask for full, which this conversation cannot give".to_string()),
                };
                assert_eq!(ceiling(parent, Agy, managed), agy, "{parent:?} {managed}");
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
