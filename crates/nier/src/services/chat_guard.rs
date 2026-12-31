//! What Chat leaves to the topics: the permission rules of its worker, and on an engine that cannot hold them, a check afterwards.

use crate::util::said::{Said, said};
use crate::AppState;
use crate::db::events as events_q;
use crate::db::topics as tq;
use crate::engine::claude_code::transcript::project_dir;
use crate::engine::claude_code::winsettings::rule_path;
use crate::engine::profile_of;
use crate::error::ServiceResult;
use crate::platform::{resolved, spellings, within};
use crate::services::conversation::{self, Append};
use crate::services::items::short_of;
use crate::services::topic_files::Areas;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub const REMOVED_TOOLS: &[&str] = &["Agent", "Agent(web-fetch)", "Workflow", "NotebookEdit", "EnterWorktree", "Monitor", "CronCreate", "RemoteTrigger", "mcp__nier__message_topic", "mcp__nier__capture"];
const GIT: &[&str] = &["add", "am", "apply", "checkout", "cherry-pick", "commit", "merge", "mv", "pull", "push", "rebase", "reset", "restore", "revert", "rm", "switch", "worktree add"];
const WORK: &[&str] = &[
    "cargo build", "cargo install", "cargo nextest", "cargo run", "cargo test", "npm ci", "npm install", "npm run", "npm start", "npm test",
    "pnpm build", "pnpm install", "pnpm run", "pnpm test", "yarn build", "yarn install", "yarn run", "yarn test", "bun install", "bun run", "bun test",
    "make", "just", "mvn", "gradle", "dotnet build", "dotnet publish", "dotnet run", "dotnet test", "go build", "go run", "go test",
    "pytest", "python -m pytest", "python3 -m pytest", "composer install", "docker build", "docker compose build", "docker compose up", "docker run",
    "kubectl apply", "terraform apply", "claude -p", "codex exec", "gh pr create", "gh pr merge", "glab mr create", "glab mr merge", "sed -i", "perl -pi",
];

/// `others`: the repositories folder and the folders of the other topics.
pub fn deny_rules(others: &[PathBuf], more_tools: &[String]) -> Vec<String> {
    let edits = others.iter().map(|p| format!("Edit({}/**)", rule_path(&p.to_string_lossy())));
    // A rule with two `*` does not match the bare command, hence the form without the last one.
    let git = GIT.iter().flat_map(|v| [format!("git {v} *"), format!("git -C * {v}"), format!("git -C * {v} *")]);
    let shell = git.chain(WORK.iter().map(|w| format!("{w} *"))).chain(["./*".to_string()]).flat_map(|c| [format!("Bash({c})"), format!("PowerShell({c})")]);
    let tools = REMOVED_TOOLS.iter().map(|t| t.to_string()).chain(more_tools.iter().cloned());
    tools.chain(edits).chain(shell).collect()
}

/// nier-update: no key made by hand, no reading of the database or of a private topic's folders and sessions.
async fn update_rules(state: &AppState) -> ServiceResult<Vec<String>> {
    let shells = |of: &str| ["Bash", "PowerShell"].map(|tool| format!("{tool}(*{of}*)"));
    let db = state.config.db_path.to_string_lossy();
    let mut rules: Vec<String> = shells("agent-key").into_iter().chain(shells(&db)).collect();
    rules.push(format!("Read({}*)", rule_path(&db)));
    for topic in tq::list_topics(&state.pool).await?.into_iter().filter(|t| t.private) {
        let areas = Areas::of(&state.config, topic.id, &topic.folder);
        let sessions = project_dir(&state.config.claude_projects_dir, Path::new(&topic.folder));
        for dir in [areas.folder, areas.scratch, sessions] {
            let dir = dir.to_string_lossy();
            rules.push(format!("Read({}/**)", rule_path(&dir)));
            rules.extend(shells(&dir));
        }
    }
    Ok(rules)
}

/// The rules of `topic`'s worker: none unless it is Chat or nier-update.
pub async fn confine(state: &AppState, topic: &tq::TopicRow) -> ServiceResult<Option<Vec<String>>> {
    if crate::services::topic_roles::is_update(state, topic.id).await? {
        return Ok(Some(update_rules(state).await?));
    }
    if topic.kind != "chat" {
        return Ok(None);
    }
    let own = Areas::of(&state.config, topic.id, &topic.folder);
    let mut others = vec![state.config.repos_dir.clone()];
    for other in tq::list_topics(&state.pool).await?.into_iter().filter(|t| t.id != topic.id) {
        let areas = Areas::of(&state.config, other.id, &other.folder);
        others.extend([areas.folder, areas.scratch]);
    }
    // A folder that holds Chat's own would stop it writing anything, by where it leads or as it is written.
    let mine = [resolved(&own.folder), resolved(&own.scratch)];
    // Each folder is resolved once: there are two for every topic.
    let others: Vec<PathBuf> = others.iter().filter(|p| p.is_absolute() && !own.folder.starts_with(p) && !own.scratch.starts_with(p)).map(|p| spellings(p)).filter(|at| at.last().is_some_and(|real| !mine.iter().any(|own| own.starts_with(real)))).flatten().collect();
    Ok(Some(deny_rules(&others, &state.config.chat_denied_tools)))
}

const SHELLS: &[&str] = &["Bash", "PowerShell", "bash", "shell", "run_command"];
const WRITES: &[&str] = &["Write", "Edit", "NotebookEdit", "write", "edit", "write_file", "edit_file", "write_to_file", "replace_file_content", "multi_replace_file_content"];
const NAMED: usize = 5;

/// Said once in a Chat whose engine cannot hold it back.
pub fn unguarded(engine: &str) -> Option<Said> {
    let p = profile_of(engine).filter(|p| !p.confines)?;
    Some(said!("Chat is not guarded on {engine}: nothing stops it from doing a topic's work. Nier says so here afterwards when it sees it.", engine = p.label))
}

/// The pattern of a shell rule, `*` standing for anything; a single ` *` at the end also matches the bare command.
fn matches(pattern: &str, command: &str) -> bool {
    if let Some(bare) = pattern.strip_suffix(" *").filter(|p| !p.contains('*')) {
        return command == bare || command.starts_with(&format!("{bare} "));
    }
    let mut parts = pattern.split('*');
    let Some(mut rest) = command.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let middle: Vec<&str> = parts.collect();
    let Some((last, inner)) = middle.split_last() else { return rest.is_empty() };
    for part in inner {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

/// The commands of a shell call, one by one, out of the `sh -c` some engines wrap them in.
fn commands(input: &Value) -> Vec<String> {
    let given = if input["command"].is_null() { &input["CommandLine"] } else { &input["command"] };
    let line = match given {
        Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        other => other.as_str().unwrap_or_default().to_string(),
    };
    let inner = line.split_once(" -lc ").or_else(|| line.split_once(" -c ")).filter(|(shell, _)| shell.ends_with("sh"));
    let line = inner.map_or(line.as_str(), |(_, script)| script.trim_matches(['"', '\'']));
    line.split(['\n', ';', '&', '|']).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
}

/// The path without its `.` and `..`, a relative one taken from `from`.
fn plain(path: &str, from: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in from.join(path).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            part => out.push(part),
        }
    }
    out
}

/// What a recorded call did that is a topic's work, by the rules a guarded Chat is refused with.
fn topic_work(rules: &[String], own: &Areas, tool: &str, input: &Value) -> Option<String> {
    if SHELLS.contains(&tool) {
        let shell: Vec<&str> = rules.iter().filter_map(|r| r.strip_prefix("Bash(")?.strip_suffix(')')).collect();
        return commands(input).into_iter().find(|c| shell.iter().any(|p| matches(p, c))).map(|c| short_of(&c));
    }
    if WRITES.contains(&tool) {
        let named = ["file_path", "path", "Path", "TargetFile"].iter().filter_map(|k| input[*k].as_str());
        let changed = input["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str());
        let outside = |p: &&str| {
            let at = plain(p, &own.folder);
            !within(&at, &own.folder) && !within(&at, &own.scratch)
        };
        return named.chain(changed).find(outside).map(|p| format!("write {p}"));
    }
    rules.iter().any(|r| r == tool).then(|| tool.to_string())
}

/// Once a turn of an unguarded Chat ends, says in it which of its calls were a topic's work.
pub async fn after_turn(state: &AppState, thread_id: i64, engine: &str, since: i64) {
    if unguarded(engine).is_none() {
        return;
    }
    if let Err(e) = report(state, thread_id, since).await {
        tracing::warn!(thread_id, error = %e, "Chat's turn was not checked for a topic's work");
    }
}

async fn report(state: &AppState, thread_id: i64, since: i64) -> ServiceResult<()> {
    let Some(thread) = tq::get_thread(&state.pool, thread_id).await? else { return Ok(()) };
    let Some(topic) = tq::get_topic(&state.pool, thread.topic_id).await? else { return Ok(()) };
    let Some(rules) = confine(state, &topic).await? else { return Ok(()) };
    let events = events_q::tool_events_since(&state.pool, thread_id, since).await?;
    let bodies: Vec<(&str, Value)> = events.iter().map(|e| (e.kind.as_str(), serde_json::from_str(&e.body_json).unwrap_or(Value::Null))).collect();
    let failed: Vec<&Value> = bodies.iter().filter(|(kind, body)| *kind == "tool_result" && body["is_error"] == true).map(|(_, body)| &body["tool_use_id"]).collect();
    let own = Areas::of(&state.config, topic.id, &topic.folder);
    let calls = bodies.iter().filter(|(kind, body)| *kind == "tool_call" && !failed.contains(&&body["id"]));
    let done: Vec<String> = calls.filter_map(|(_, body)| topic_work(&rules, &own, body["name"].as_str()?, &body["input"])).collect();
    if done.is_empty() {
        return Ok(());
    }
    let named = done.iter().take(NAMED).cloned().collect::<Vec<_>>().join("; ");
    let text = match done.len().checked_sub(NAMED).filter(|n| *n > 0) {
        Some(n) => said!("Chat did topic work here: {done} and {n} more. To move it to a topic of its own, choose \"Split from here...\" on your message.", done = named, n = n),
        None => said!("Chat did topic work here: {done}. To move it to a topic of its own, choose \"Split from here...\" on your message.", done = named),
    };
    conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: text.body(), internal: false, source_uuid: None, ts: None }).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_shell_rules_read_a_command_as_the_worker_settings_do() {
        for (pattern, command) in [("cargo test *", "cargo test"), ("cargo test *", "cargo test -p x"), ("git -C * push", "git -C /r push"), ("git -C * push *", "git -C /r push origin"), ("./*", "./build.sh")] {
            assert!(matches(pattern, command), "{pattern}: {command}");
        }
        for (pattern, command) in [("cargo test *", "cargo testing"), ("git -C * push", "git -C /r pushed"), ("git push *", "git log push"), ("./*", "sh build.sh")] {
            assert!(!matches(pattern, command), "{pattern}: {command}");
        }
    }

    #[test]
    fn the_recorded_calls_of_every_engine_are_read() {
        let rules = deny_rules(&[PathBuf::from("/r")], &["mcp__helpers__spawn".into()]);
        let own = Areas { folder: "/t/1".into(), scratch: "/c/1".into() };
        let work = |tool: &str, input: Value| topic_work(&rules, &own, tool, &input);
        assert_eq!(work("Bash", json!({"command": "/bin/bash -lc 'cd /r/shop && git commit -am x'"})).as_deref(), Some("git commit -am x"));
        assert_eq!(work("shell", json!({"command": ["git", "push"]})).as_deref(), Some("git push"));
        assert_eq!(work("run_command", json!({"CommandLine": "ls; npm install"})).as_deref(), Some("npm install"));
        assert_eq!(work("edit", json!({"path": "/r/shop/a.js"})).as_deref(), Some("write /r/shop/a.js"));
        assert_eq!(work("write_file", json!({"Path": "../2/notes.md"})).as_deref(), Some("write ../2/notes.md"));
        assert_eq!(work("Edit", json!({"file_path": "/t/1/out/a.md", "changes": [{"path": "/r/b.rs"}]})).as_deref(), Some("write /r/b.rs"));
        assert_eq!(work("mcp__helpers__spawn", json!({})).as_deref(), Some("mcp__helpers__spawn"));
        for (tool, input) in [("Bash", json!({"command": "git log --oneline"})), ("write", json!({"path": "out/a.md"})), ("Write", json!({"file_path": "/c/1/tmp/x"})), ("Read", json!({"file_path": "/r/a"})), ("view_file", json!({"Path": "/r/a"}))] {
            assert_eq!(work(tool, input.clone()), None, "{tool} {input}");
        }
    }
}
