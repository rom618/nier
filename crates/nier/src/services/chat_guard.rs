//! What Chat leaves to the topics, as the permission rules of its worker.

use crate::AppState;
use crate::db::topics as tq;
use crate::engine::claude_code::winsettings::rule_path;
use crate::error::ServiceResult;
use crate::services::topic_files::Areas;
use std::path::PathBuf;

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

/// The rules of `topic`'s worker: none unless it is Chat.
pub async fn confine(state: &AppState, topic: &tq::TopicRow) -> ServiceResult<Option<Vec<String>>> {
    if topic.kind != "chat" {
        return Ok(None);
    }
    let own = Areas::of(&state.config, topic.id, &topic.folder);
    let mut others = vec![state.config.repos_dir.clone()];
    for other in tq::list_topics(&state.pool).await?.into_iter().filter(|t| t.id != topic.id) {
        let areas = Areas::of(&state.config, other.id, &other.folder);
        others.extend([areas.folder, areas.scratch]);
    }
    // A folder that holds Chat's own would stop it writing anything.
    others.retain(|p| p.is_absolute() && !own.folder.starts_with(p) && !own.scratch.starts_with(p));
    Ok(Some(deny_rules(&others, &state.config.chat_denied_tools)))
}
