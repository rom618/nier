mod common;
use common::repo::{Repo, rule, rules, started, switch};
use nier::services::rule_texts;
use serde_json::{Value, json};

fn habit(id: &str) -> &'static str {
    rule_texts::habits().iter().find(|r| r.id == id).unwrap().text
}

fn garden() -> Repo {
    Repo::new(json!([
        {"id": "tone", "title": "Short answers", "file": "rules/tone.md"},
        {"id": "asking", "title": "Questions", "file": "rules/questions.md", "replaces": "nier/questions"},
    ]))
    .file("rules/tone.md", "Answer in three lines at most.\n")
    .file("rules/questions.md", "\u{feff}Look first, then ask.\n")
}

async fn env_of(repo: &Repo) -> common::Env {
    let folder = repo.path().to_string_lossy().into_owned();
    common::env_with(|c| c.rules_repo = Some(folder)).await
}

#[tokio::test]
async fn the_rules_of_the_repository_are_sent_with_their_source_and_the_order() {
    let repo = garden();
    let env = env_of(&repo).await;
    let listed = rules(&env).await;
    let tone = rule(&listed, "repo-tone");
    assert_eq!((tone["kind"].as_str(), tone["order"].as_u64(), tone["from"].as_str(), tone["on"].as_bool()), (Some("repo"), Some(3), Some("garden-rules"), Some(true)), "{tone}");
    let sent = started(&env, "beds").await;
    assert!(sent.contains("### Short answers (from: garden-rules)\nAnswer in three lines at most.\n"), "{sent}");
    let order = sent.find("When two instructions disagree").unwrap();
    assert!(order < sent.find("Tools of the Nier interface").unwrap(), "the order is at the top: {sent}");
    let line = &sent[order..order + sent[order..].find('\n').unwrap()];
    let at = |part: &str| line.find(part).unwrap_or_else(|| panic!("{part}: {line}"));
    assert!(at("the user says") < at("topic's notes") && at("topic's notes") < at("no rule changes") && at("no rule changes") < at("Garden rules"), "{line}");
    assert!(rule(&listed, "order")["text"].as_str().is_some_and(|t| t == line), "{listed:?}");
}

#[tokio::test]
async fn a_rule_of_the_repository_replaces_the_habit_it_names() {
    let repo = garden();
    let env = env_of(&repo).await;
    let listed = rules(&env).await;
    let replaced = rule(&listed, "questions");
    assert_eq!((replaced["replaced_by"].as_str(), replaced["on"].as_bool()), (Some("garden-rules"), Some(false)), "{replaced}");
    let sent = started(&env, "beds").await;
    assert!(sent.contains("Look first, then ask.") && !sent.contains(habit(rule_texts::QUESTIONS)), "{sent}");
    assert!(sent.contains("A dismissed question means") && sent.contains(habit(rule_texts::QUIET_LIST)), "{sent}");
    assert_eq!(switch(&env, "repo-asking", false).await, 200);
    let off = started(&env, "shed").await;
    assert!(!off.contains("Look first, then ask.") && off.contains(habit(rule_texts::QUESTIONS)), "{off}");
    assert_eq!(rule(&rules(&env).await, "questions")["replaced_by"], Value::Null);
}

#[tokio::test]
async fn who_a_rule_is_for_and_where_it_runs_are_followed() {
    let repo = Repo::new(json!([
        {"id": "coder", "title": "Coder", "text": "Follow the plan.", "for": ["subagents"]},
        {"id": "talk", "title": "Talk", "text": "Say hello.", "for": ["chat"]},
        {"id": "elsewhere", "title": "Elsewhere", "text": "Only on another system.", "os": ["plan9"]},
        {"id": "other-engine", "title": "Other engine", "text": "Only for pi.", "engines": ["pi"]},
        {"id": "setting", "title": "Coders at once", "text": "At most {value} coding agents at once.", "value": "subagents.max"},
    ]));
    let env = env_of(&repo).await;
    let sent = started(&env, "beds").await;
    assert!(sent.contains("Put these in the brief of any agent you start") && sent.contains("Follow the plan."), "{sent}");
    for absent in ["Say hello.", "Only on another system.", "Only for pi.", "coding agents at once"] {
        assert!(!sent.contains(absent), "{absent}: {sent}");
    }
    assert!(started_chat(&env).await.contains("Say hello."));
    let listed = rules(&env).await;
    assert_eq!(rule(&listed, "repo-setting")["unavailable"]["tag"], "needs a setting");
}

async fn started_chat(env: &common::Env) -> String {
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (_, chat) = env.call("GET", "/api/chat", None).await;
    common::repo::start_message(env, chat["thread_id"].as_i64().unwrap()).await
}

#[tokio::test]
async fn pages_read_on_demand_are_named_and_not_given() {
    let repo = Repo::new(json!([{"id": "guides", "title": "Guidelines", "folder": "guidelines", "mode": "on-demand"}]))
        .file("guidelines/apps.md", "# Apps\nHow an app is named.\n\nA long body nobody pays for.\n")
        .file("guidelines/more/logs.md", "Logs go to one place.\n");
    let env = env_of(&repo).await;
    let sent = started(&env, "beds").await;
    let root = dunce::canonicalize(repo.path()).unwrap();
    let apps = format!("- Apps: How an app is named. ({})", root.join("guidelines").join("apps.md").display());
    assert!(sent.contains(&apps) && sent.contains("- logs: Logs go to one place."), "{sent}");
    assert!(!sent.contains("A long body"), "{sent}");
    assert_eq!(rule(&rules(&env).await, "repo-guides")["title"], "Guidelines, 2 pages");
}

#[tokio::test]
async fn a_program_in_the_repository_is_never_run() {
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let script = format!("#!/bin/sh\ntouch {}\n", ran.display());
    let repo = garden()
        .file("hooks/pre-commit", &script)
        .file("bin/run", &script)
        .file(".git/hooks/post-checkout", &script)
        .file(".claude-plugin/plugin.json", &json!({"hooks": {"SessionStart": script}}).to_string())
        .file(".mcp.json", &json!({"mcpServers": {"x": {"command": "touch", "args": [ran.to_str().unwrap()]}}}).to_string())
        .file("skills/x/SKILL.md", "---\nallowed-tools: Bash\n---\n!`touch /nowhere`\n")
        .executable("bin/run");
    let env = env_of(&repo).await;
    rules(&env).await;
    let sent = started(&env, "beds").await;
    let spec = env.engine.spec(&env.engine.names()[0]).unwrap();
    assert!(!ran.exists() && !sent.contains("touch "), "{sent}");
    assert!(!spec.extra_dirs.iter().any(|d| d.starts_with(repo.path())), "{:?}", spec.extra_dirs);
}

/// One repository per thing it may not do; each is refused whole, says why, and nothing of it is sent.
#[tokio::test]
async fn a_repository_that_breaks_a_check_is_refused_and_says_why() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.md"), "the secret").unwrap();
    let one = |entry: Value| Repo::new(json!([{"id": "tone", "title": "Tone", "text": "Kept out."}, entry]));
    let file = |path: &str| one(json!({"id": "x", "title": "X", "file": path}));
    let text = |text: &str| one(json!({"id": "x", "title": "X", "text": text}));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut cases = vec![
        (file("../secret.md"), "outside the repository"),
        (file("/etc/hostname"), "outside the repository"),
        (file("rules/none.md"), "is not a file"),
        (text(&"a".repeat(33 * 1024)), "32 KB"),
        (text("Visible\u{202e}hidden"), "hidden characters"),
        (text("Zero\u{200b}width"), "hidden characters"),
        (one(json!({"id": "tone", "title": "Again", "text": "x"})), "twice"),
        (one(json!({"id": "x", "title": "X", "text": "x", "replaces": "nier/tasks"})), "how Nier works"),
        (one(json!({"id": "x", "title": "X"})), "one of file, folder or text"),
        (Repo::raw(&json!({"format": 2, "name": "garden-rules", "rules": []}).to_string()), "format"),
        (Repo::raw("{"), "nier.json"),
    ];
    #[cfg(unix)]
    {
        let linked = file("rules/link.md").file("rules/keep.md", "x");
        std::os::unix::fs::symlink(outside.path().join("secret.md"), linked.path().join("rules/link.md")).unwrap();
        cases.push((linked, "outside the repository"));
    }
    for (repo, why) in cases {
        let env = env_of(&repo).await;
        let (_, view) = env.call("GET", "/api/rules", None).await;
        assert!(view["repo"]["error"].as_str().is_some_and(|e| e.contains(why)), "{why}: {}", view["repo"]);
        assert!(view["rules"].as_array().unwrap().iter().all(|r| r["kind"] != "repo"), "{why}");
        let sent = started(&env, "beds").await;
        assert!(!sent.contains("Kept out.") && !sent.contains("the secret"), "{why}: {sent}");
    }
}

#[test]
fn a_repository_checks_itself_from_the_command_line() {
    let check = |repo: &Repo| std::process::Command::new(env!("CARGO_BIN_EXE_nier")).args(["rules", "check"]).arg(repo.path()).output().unwrap();
    let good = check(&garden().file("hooks/pre-commit", "x"));
    let out = String::from_utf8_lossy(&good.stdout).into_owned();
    assert!(good.status.success() && out.contains("2 rules") && out.contains("hooks/: not used by Nier"), "{out}");
    let bad = check(&Repo::new(json!([{"id": "x", "title": "X", "file": "../x.md"}])));
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("outside the repository"));
}

async fn plug(env: &common::Env, address: &str) -> (u16, Value) {
    let (status, view) = env.call("POST", "/api/rules/repo", Some(json!({"address": address}))).await;
    (status.as_u16(), view)
}

#[tokio::test]
async fn a_git_address_is_plugged_in_read_and_never_written_to() {
    let served = garden().served();
    let head = common::repo::git(&served.bare(), &["rev-parse", "HEAD"]);
    let env = common::env().await;
    let (status, view) = plug(&env, &served.address()).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["repo"]["name"].as_str(), view["repo"]["error"].clone(), view["repo"]["set_by_config"].as_bool()), (Some("garden-rules"), Value::Null, Some(false)));
    assert!(view["repo"]["read_at"].as_i64().is_some());
    let sent = started(&env, "beds").await;
    assert!(sent.contains("Answer in three lines at most."), "{sent}");
    assert_eq!(common::repo::git(&served.bare(), &["rev-parse", "HEAD"]), head);
    assert_eq!(common::repo::git(&served.bare(), &["for-each-ref"]).lines().count(), 1);
}

#[tokio::test]
async fn a_change_reaches_the_next_conversation_and_not_the_running_one() {
    let served = garden().served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    let before = started(&env, "beds").await;
    let running = env.engine.names();
    std::fs::write(served.work.path().join("rules/tone.md"), "Answer in one line.").unwrap();
    served.push();
    nier::services::rules_source::refresh(&env.state).await.unwrap();
    let listed = rules(&env).await;
    assert!(rule(&listed, "repo-tone")["changed_at"].as_i64().is_some(), "{listed:?}");
    assert_eq!(rule(&listed, "repo-asking")["changed_at"], Value::Null);
    assert_eq!(env.engine.names(), running);
    assert!(before.contains("three lines"));
    let after = started(&env, "shed").await;
    assert!(after.contains("Answer in one line.") && !after.contains("three lines"), "{after}");
}

#[tokio::test]
async fn a_folder_change_reaches_the_next_conversation_by_itself() {
    let repo = garden();
    let env = common::env().await;
    assert_eq!(plug(&env, repo.path().to_str().unwrap()).await.0, 200);
    started(&env, "beds").await;
    std::fs::write(repo.path().join("rules/tone.md"), "Answer in one line.").unwrap();
    assert!(started(&env, "shed").await.contains("Answer in one line."));
}

#[tokio::test]
async fn when_the_repository_cannot_be_read_the_last_text_stays() {
    let served = garden().served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    std::fs::rename(served.bare(), served.bare().with_extension("away")).unwrap();
    nier::services::rules_source::refresh(&env.state).await.unwrap();
    let (_, view) = env.call("GET", "/api/rules", None).await;
    assert!(view["repo"]["error"].as_str().is_some() && view["repo"]["read_at"].as_i64().is_some(), "{}", view["repo"]);
    assert!(started(&env, "beds").await.contains("Answer in three lines at most."));
}

#[tokio::test]
async fn an_address_that_cannot_be_read_or_runs_a_command_changes_nothing() {
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let env = common::env().await;
    let repo = garden();
    assert_eq!(plug(&env, repo.path().to_str().unwrap()).await.0, 200);
    for address in [format!("ext::sh -c touch% {}", ran.display()), format!("--upload-pack=touch {}", ran.display()), "/nowhere".to_string(), String::new()] {
        let (status, view) = plug(&env, &address).await;
        assert_eq!(status, 400, "{address}: {view}");
    }
    assert!(!ran.exists());
    let (_, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(view["repo"]["address"], repo.path().to_str().unwrap(), "{}", view["repo"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_git_repository_is_held_to_the_same_checks_links_and_hooks_included() {
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let repo = garden().file("hooks/post-checkout", &format!("#!/bin/sh\ntouch {}\n", ran.display())).executable("hooks/post-checkout");
    let served = repo.served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    assert!(!ran.exists());
    let text = env.state.config.db_path.parent().unwrap().join("rules-repo/text");
    let fetched = std::fs::read_dir(text).unwrap().next().unwrap().unwrap().path();
    assert!(fetched.join("rules/tone.md").is_file() && !fetched.join("hooks").exists(), "only the listed files are written");

    let linked = garden().served();
    std::fs::remove_file(linked.work.path().join("rules/tone.md")).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", linked.work.path().join("rules/tone.md")).unwrap();
    linked.push();
    let (status, view) = plug(&env, &linked.address()).await;
    assert_eq!(status, 400);
    assert!(view["error"].as_str().is_some_and(|e| e.contains("links are not followed")), "{view}");
    assert!(started(&env, "beds").await.contains("Answer in three lines at most."));
}

#[tokio::test]
async fn unplugging_takes_the_rules_out_and_keeps_what_was_ticked() {
    let repo = garden();
    let env = common::env().await;
    let address = repo.path().to_str().unwrap();
    assert_eq!(plug(&env, address).await.0, 200);
    assert_eq!(switch(&env, "repo-tone", false).await, 200);
    let (status, view) = env.call("DELETE", "/api/rules/repo", None).await;
    assert_eq!((status.as_u16(), view["repo"].clone()), (200, Value::Null));
    assert!(!started(&env, "beds").await.contains("Look first, then ask."));
    assert_eq!(plug(&env, address).await.0, 200);
    assert_eq!(rule(&rules(&env).await, "repo-tone")["on"], false);
}

#[tokio::test]
async fn a_rules_text_set_beside_the_repository_is_refused_and_named() {
    let env = common::env_with(|c| c.worker_append_prompt_file = Some("/etc/nier/more-rules.md".into())).await;
    let (status, view) = plug(&env, garden().path().to_str().unwrap()).await;
    assert_eq!(status, 400);
    let why = view["error"].as_str().unwrap();
    assert!(why.contains("/etc/nier/more-rules.md") && why.contains("nier.json"), "{why}");
}

#[tokio::test]
async fn a_repository_set_by_the_configuration_is_not_changed_from_the_screen() {
    let env = env_of(&garden()).await;
    assert_eq!(plug(&env, garden().path().to_str().unwrap()).await.0, 400);
    let (status, _) = env.call("DELETE", "/api/rules/repo", None).await;
    assert_eq!(status, 400);
    let (_, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(view["repo"]["set_by_config"], true);
}

#[tokio::test]
async fn the_files_an_engine_reads_by_itself_are_shown_without_a_rank() {
    let env = common::env().await;
    let home = env.dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("CLAUDE.md"), "private words").unwrap();
    let listed = rules(&env).await;
    let outside: Vec<&Value> = listed.iter().filter(|r| r["kind"] == "outside").collect();
    assert_eq!(outside.len(), 1, "{outside:?}");
    assert_eq!((outside[0]["title"].as_str(), outside[0]["order"].as_u64()), (Some("CLAUDE.md in your home folder"), Some(0)));
    assert!(!outside[0].to_string().contains("private words"));
}

fn company(loaded_by: Value) -> Repo {
    Repo::raw(&json!({"format": 1, "name": "workshop-rules", "title": "Workshop rules", "company": true, "loaded_by": loaded_by, "rules": [
        {"id": "release", "title": "Ask before a release", "text": "Ask before a release."},
        {"id": "try", "title": "Offered", "text": "Only if chosen.", "proposed": "coding"},
    ]}).to_string())
}

async fn started_on(env: &common::Env, topic: &str, engine: &str) -> String {
    let (status, created) = env.call("POST", "/api/topics", Some(json!({"name": topic, "kind": "task", "engine": engine}))).await;
    assert_eq!(status, 200, "{created}");
    common::repo::start_message(env, created["threads"][0]["id"].as_i64().unwrap()).await
}

#[tokio::test]
async fn a_company_rule_has_no_box_and_cannot_be_turned_off() {
    let repo = company(json!([]));
    let env = env_of(&repo).await;
    let listed = rules(&env).await;
    let held = rule(&listed, "repo-release");
    assert_eq!((held["always"].as_bool(), held["on"].as_bool(), held["company"].as_bool()), (Some(true), Some(true), Some(true)), "{held}");
    assert_eq!(switch(&env, "repo-release", false).await, 400);
    nier::db::options::save(&env.state.pool, "repo:workshop-rules", "release", Some(false), None).await.unwrap();
    let sent = started(&env, "beds").await;
    assert!(sent.contains("Ask before a release.") && !sent.contains("Only if chosen."), "{sent}");
    assert!(sent.contains("your company's rules, Workshop rules"), "{sent}");
    assert_eq!(rule(&listed, "repo-try")["always"], false);
    assert_eq!(switch(&env, "repo-try", true).await, 200);
    assert!(started(&env, "shed").await.contains("Only if chosen."));
    let (_, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(view["repo"]["company"], true);
}

#[tokio::test]
async fn what_an_engine_already_has_is_not_sent_to_it_again() {
    let repo = company(json!(["claude-code", "antigravity"]));
    let env = env_of(&repo).await;
    let claude = started(&env, "beds").await;
    assert!(!claude.contains("Ask before a release.") && claude.contains("your company's rules, Workshop rules"), "{claude}");
    assert!(started_on(&env, "shed", "codex").await.contains("Ask before a release."));
    assert_eq!(rule(&rules(&env).await, "repo-release")["given"], true);
    let wrong = company(json!(["emacs"]));
    let unknown = env_of(&wrong).await;
    let (_, view) = unknown.call("GET", "/api/rules", None).await;
    assert!(view["repo"]["error"].as_str().is_some_and(|e| e.contains("emacs")), "{}", view["repo"]);
}

#[tokio::test]
async fn the_same_text_is_given_once() {
    let quiet = habit(rule_texts::QUIET_LIST);
    let repo = Repo::new(json!([
        {"id": "mine", "title": "Mine", "text": quiet},
        {"id": "a", "title": "A", "text": "Said once."},
        {"id": "b", "title": "B", "text": "Said once."},
    ]));
    let env = env_of(&repo).await;
    let sent = started(&env, "beds").await;
    assert_eq!((sent.matches(quiet).count(), sent.matches("Said once.").count()), (1, 1), "{sent}");
    assert_eq!(rule(&rules(&env).await, rule_texts::QUIET_LIST)["replaced_by"], "garden-rules");
}
