use super::adapter::{AdapterConfig, claude_command};
use crate::engine::{Access, EngineError, EngineResult, Limits, WorkerSpec};
use std::path::Path;

/// The command of a worker: a conversation's, or a sub-agent's kept inside its limits.
pub fn command(cfg: &AdapterConfig, spec: &WorkerSpec, settings: &Path, mcp: &Path, session_id: Option<&str>, rules: Option<&Path>) -> EngineResult<Vec<String>> {
    let mut command = claude_command(cfg, spec, settings, mcp, session_id, rules);
    if let Some(limits) = &spec.limits {
        command.extend(limit_args(limits)?);
    }
    Ok(command)
}

fn limit_args(limits: &Limits) -> EngineResult<Vec<String>> {
    let args: &[&str] = match limits.access {
        Access::Read if limits.network => &["--tools", "Read,Grep,Glob,WebFetch,WebSearch", "--disallowedTools", "mcp__*"],
        Access::Read => &["--tools", "Read,Grep,Glob", "--disallowedTools", "mcp__*"],
        Access::Full => &["--disallowedTools", "Agent,Workflow,AskUserQuestion,ExitPlanMode,mcp__nier__*"],
        Access::Work => return Err(EngineError::Failed("Claude Code has no work level".into())),
    };
    Ok(args.iter().map(|a| a.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AdapterConfig {
        AdapterConfig::new("claude".into(), "/p".into(), "/w".into(), "/n".into(), "/s".into())
    }

    fn spec(limits: Option<Limits>) -> WorkerSpec {
        WorkerSpec { name: "nier-sub-1".into(), cwd: "/t/topic".into(), model: "m".into(), perm_mode: "auto".into(), settings_dir: "/t/w".into(), extra_dirs: vec!["/t/scratch".into()], env: vec![("NIER_WORKER_TOKEN".into(), "tok".into())], limits, ..Default::default() }
    }

    fn limits(access: Access, network: bool) -> Option<Limits> {
        Some(Limits { access, network, writable: vec![], deny_read: vec![], managed: false })
    }

    fn line(spec: &WorkerSpec) -> Vec<String> {
        command(&cfg(), spec, Path::new("/w/s.json"), Path::new("/w/m.json"), Some("id"), None).unwrap()
    }

    const COMMON: [&str; 8] = ["--model", "m", "--permission-mode", "auto", "--add-dir", "/t/scratch", "--session-id", "id"];

    fn expected(before: &[&str], after: &[&str]) -> Vec<String> {
        ["claude", "--settings", "/w/s.json"].iter().chain(before).chain(COMMON.iter()).chain(after).map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_conversation_starts_with_the_same_command_as_before() {
        assert_eq!(line(&spec(None)), expected(&["--mcp-config", "/w/m.json"], &[]));
    }

    #[test]
    fn a_reading_sub_agent_has_reading_tools_only() {
        assert_eq!(line(&spec(limits(Access::Read, false))), expected(&["--strict-mcp-config"], &["--tools", "Read,Grep,Glob", "--disallowedTools", "mcp__*"]));
        assert_eq!(line(&spec(limits(Access::Read, true))), expected(&["--strict-mcp-config"], &["--tools", "Read,Grep,Glob,WebFetch,WebSearch", "--disallowedTools", "mcp__*"]));
    }

    #[test]
    fn a_full_sub_agent_starts_no_agent_asks_nothing_and_has_no_nier_tool() {
        let full = line(&spec(limits(Access::Full, true)));
        assert_eq!(full, expected(&[], &["--disallowedTools", "Agent,Workflow,AskUserQuestion,ExitPlanMode,mcp__nier__*"]));
        assert!(!full.iter().any(|a| a.contains("tok")));
    }

    #[test]
    fn claude_code_has_no_work_level() {
        let refused = command(&cfg(), &spec(limits(Access::Work, false)), Path::new("/w/s.json"), Path::new("/w/m.json"), None, None);
        assert!(matches!(refused, Err(EngineError::Failed(why)) if why == "Claude Code has no work level"));
    }
}
