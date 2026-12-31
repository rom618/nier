use crate::engine::{Access, Limits};
use std::path::Path;

pub const PROFILE: &str = "nier_sub";

fn key(path: &Path) -> String {
    serde_json::Value::from(path.to_string_lossy()).to_string()
}

/// The `-c` settings that keep a sub-agent's Codex, started in `cwd`, inside its limits.
pub fn settings(limits: &Limits, cwd: &Path) -> Vec<String> {
    let mut set = vec!["agents.enabled=false".to_string()];
    if !limits.network {
        set.push("web_search=\"disabled\"".into());
    }
    // Without it, `thread/start` writes the trust of this folder in the person's `config.toml`.
    set.push(format!("projects={{{}={{trust_level=\"trusted\"}}}}", key(cwd)));
    if !profiled(Some(limits)) {
        return set;
    }
    let works = limits.access == Access::Work;
    let base = if works { ":workspace" } else { ":read-only" };
    set.push(format!("permissions.{PROFILE}.extends=\"{base}\""));
    set.push(format!("default_permissions=\"{PROFILE}\""));
    let mut files: Vec<String> = limits.deny_read.iter().map(|p| format!("{}=\"deny\"", key(p))).collect();
    if works {
        files.extend([":slash_tmp", ":tmpdir"].map(|temp| format!("\"{temp}\"=\"read\"")));
    }
    if !files.is_empty() {
        set.push(format!("permissions.{PROFILE}.filesystem={{{}}}", files.join(",")));
    }
    if works && !limits.writable.is_empty() {
        let roots: Vec<String> = limits.writable.iter().map(|p| format!("{}=true", key(p))).collect();
        set.push(format!("permissions.{PROFILE}.workspace_roots={{{}}}", roots.join(",")));
    }
    set.push(format!("permissions.{PROFILE}.network.enabled={}", limits.network));
    set
}

/// Whether the thread takes the profile of `settings`; a full one keeps the `sandbox` of a conversation.
pub fn profiled(limits: Option<&Limits>) -> bool {
    limits.is_some_and(|l| l.access != Access::Full)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(access: Access, network: bool, writable: &[&str], deny_read: &[&str]) -> Limits {
        let paths = |list: &[&str]| list.iter().map(Into::into).collect();
        Limits { access, network, writable: paths(writable), deny_read: paths(deny_read), managed: false }
    }

    fn of(limits: Limits) -> Vec<String> {
        settings(&limits, Path::new("/t/topic"))
    }

    const TRUST: &str = r#"projects={"/t/topic"={trust_level="trusted"}}"#;

    #[test]
    fn a_reading_sub_agent_takes_a_profile_that_hides_the_secret_files() {
        assert_eq!(
            of(limits(Access::Read, false, &[], &["/h/key", "/h/token"])),
            [
                "agents.enabled=false",
                r#"web_search="disabled""#,
                TRUST,
                r#"permissions.nier_sub.extends=":read-only""#,
                r#"default_permissions="nier_sub""#,
                r#"permissions.nier_sub.filesystem={"/h/key"="deny","/h/token"="deny"}"#,
                "permissions.nier_sub.network.enabled=false",
            ]
        );
    }

    #[test]
    fn a_working_sub_agent_writes_in_its_folders_and_not_in_tmp() {
        assert_eq!(
            of(limits(Access::Work, true, &["/t/topic", "/t/scratch"], &["/h/key"])),
            [
                "agents.enabled=false",
                TRUST,
                r#"permissions.nier_sub.extends=":workspace""#,
                r#"default_permissions="nier_sub""#,
                r#"permissions.nier_sub.filesystem={"/h/key"="deny",":slash_tmp"="read",":tmpdir"="read"}"#,
                r#"permissions.nier_sub.workspace_roots={"/t/topic"=true,"/t/scratch"=true}"#,
                "permissions.nier_sub.network.enabled=true",
            ]
        );
    }

    #[test]
    fn a_full_sub_agent_has_no_profile() {
        assert_eq!(of(limits(Access::Full, true, &[], &["/h/key"])), ["agents.enabled=false", TRUST]);
        assert!(!profiled(Some(&limits(Access::Full, true, &[], &[]))) && !profiled(None));
        assert!(profiled(Some(&limits(Access::Read, false, &[], &[]))) && profiled(Some(&limits(Access::Work, false, &[], &[]))));
    }

    #[test]
    fn a_folder_name_with_a_quote_and_a_space_is_escaped() {
        let set = settings(&limits(Access::Work, false, &[r#"/t/a "b" c"#], &[]), Path::new(r#"/t/it's "x""#));
        assert!(set.contains(&r#"projects={"/t/it's \"x\""={trust_level="trusted"}}"#.to_string()), "{set:?}");
        assert!(set.contains(&r#"permissions.nier_sub.workspace_roots={"/t/a \"b\" c"=true}"#.to_string()), "{set:?}");
    }
}
