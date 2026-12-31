/// The command-line programs that start an agent.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineKind {
    ClaudeCode,
    Pi,
    Codex,
    Agy,
}

impl EngineKind {
    pub const ALL: [EngineKind; 4] = [EngineKind::ClaudeCode, EngineKind::Pi, EngineKind::Codex, EngineKind::Agy];
    pub const DEFAULT: EngineKind = EngineKind::ClaudeCode;

    pub const fn id(self) -> &'static str {
        match self {
            EngineKind::ClaudeCode => "claude-code",
            EngineKind::Pi => "pi",
            EngineKind::Codex => "codex",
            EngineKind::Agy => "agy",
        }
    }

    pub fn parse(id: &str) -> Option<EngineKind> {
        EngineKind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The engine an agent named, also by its usual name; stored ids are read with `parse`.
    pub fn said(word: &str) -> Result<EngineKind, String> {
        let named = EngineKind::parse(word).or_else(|| match word.to_lowercase().as_str() {
            "claude" | "claude code" => Some(EngineKind::ClaudeCode),
            "antigravity" => Some(EngineKind::Agy),
            _ => None,
        });
        named.ok_or_else(|| format!("{word} is not an engine: claude-code, codex, agy or pi"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_unknown_is_none() {
        for k in EngineKind::ALL {
            assert_eq!(EngineKind::parse(k.id()), Some(k));
        }
        assert_eq!(EngineKind::parse("unknown"), None);
        assert_eq!(EngineKind::parse(""), None);
        assert_eq!(EngineKind::DEFAULT.id(), "claude-code");
        let ids: Vec<&str> = EngineKind::ALL.iter().map(|k| k.id()).collect();
        assert_eq!(ids, ["claude-code", "pi", "codex", "agy"]);
    }

    #[test]
    fn an_agent_may_name_an_engine_by_its_usual_name() {
        use EngineKind::{Agy, ClaudeCode, Codex, Pi};
        let words = ["claude-code", "codex", "agy", "pi", "claude", "Claude", "Claude Code", "antigravity", "Antigravity"];
        assert_eq!(words.map(|w| EngineKind::said(w).unwrap()), [ClaudeCode, Codex, Agy, Pi, ClaudeCode, ClaudeCode, ClaudeCode, Agy, Agy]);
        assert_eq!(EngineKind::said("gpt"), Err("gpt is not an engine: claude-code, codex, agy or pi".into()));
        assert_eq!(EngineKind::parse("claude"), None);
    }
}
