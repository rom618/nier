//! The configured folders reached through a link, as when ~/.cache was moved to another disk.
#![cfg(unix)]
mod common;
use nier::engine::claude_code::adapter::{secret_deny_rules, settings_json};
use nier::engine::claude_code::transcript::{project_dir, project_dir_name};
use nier::services::folder_trust;
use serde_json::json;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `one` and `two` are links to `disk`; the topics, scratch and repos folders are configured through `one`.
struct Rig {
    env: common::Env,
    one: PathBuf,
    two: PathBuf,
    disk: PathBuf,
}

async fn rig_with(tune: impl FnOnce(&mut nier::config::Config, &Path)) -> Rig {
    let env = common::env_with(|c| {
        let root = c.topics_dir.parent().unwrap().to_path_buf();
        std::fs::create_dir(root.join("disk")).unwrap();
        for link in ["one", "two"] {
            symlink(root.join("disk"), root.join(link)).unwrap();
        }
        c.topics_dir = root.join("one/topics");
        c.scratch_dir = root.join("one/scratch");
        c.repos_dir = root.join("one/repos");
        c.todo_owner = "sam".into();
        tune(c, &root);
    })
    .await;
    let root = env.dir.path().to_path_buf();
    let disk = root.canonicalize().unwrap().join("disk");
    Rig { env, one: root.join("one"), two: root.join("two"), disk }
}

async fn rig() -> Rig {
    rig_with(|_, _| {}).await
}

impl Rig {
    async fn topic(&self, name: &str) -> i64 {
        let (_, t) = self.env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
        t["id"].as_i64().unwrap()
    }

    async fn stored(&self, id: i64) -> String {
        nier::db::topics::get_topic(&self.env.state.pool, id).await.unwrap().unwrap().folder
    }

    /// What a database rewritten by an earlier build of this branch holds.
    async fn store(&self, id: i64, folder: &Path) {
        for sql in ["UPDATE topics SET folder = ?1 WHERE id = ?2", "UPDATE topic_folders SET path = ?1 WHERE topic_id = ?2"] {
            sqlx::query(sql).bind(folder.to_str().unwrap()).bind(id).execute(&self.env.state.pool).await.unwrap();
        }
    }

    /// The topic each TODO page of these folders is given.
    async fn targets(&self, folders: &[PathBuf]) -> Vec<Option<i64>> {
        let pages = self.env.state.config.docs_repos[0].join("topics");
        std::fs::create_dir_all(&pages).unwrap();
        for (n, folder) in folders.iter().enumerate() {
            let page = format!("---\nname: page-{n:02}\nfolder: {}\nowner: shared\n---\n\n## Open\n\n- [ ] item {n:02}\n", folder.display());
            std::fs::write(pages.join(format!("page-{n:02}.md")), page).unwrap();
        }
        let (status, report) = self.env.call("POST", "/api/todo/import", Some(json!({"dry_run": true, "map": {}}))).await;
        assert_eq!(status.as_u16(), 200, "{report}");
        report["lines"].as_array().unwrap().iter().map(|l| l["target"]["topic_id"].as_i64()).collect()
    }
}

#[tokio::test]
async fn a_folder_stored_as_written_is_found_by_the_real_path_and_through_another_link() {
    let r = rig().await;
    let id = r.topic("gamma").await;
    let written = r.one.join(format!("topics/{id}"));
    assert_eq!(Path::new(&r.stored(id).await), written);
    let asked = [r.disk.join(format!("topics/{id}")), r.two.join(format!("topics/{id}/work")), written.clone()];
    assert_eq!(r.targets(&asked).await, [Some(id); 3]);
    assert_eq!(Path::new(&r.stored(id).await), written);
}

#[tokio::test]
async fn a_folder_stored_by_its_real_path_is_found_through_the_link() {
    let r = rig().await;
    let id = r.topic("gamma").await;
    r.store(id, &r.disk.join(format!("topics/{id}"))).await;
    assert_eq!(r.targets(&[r.one.join(format!("topics/{id}")), r.two.join(format!("topics/{id}"))]).await, [Some(id); 2]);
    let note = r.disk.join(format!("topics/{id}/handoffs"));
    std::fs::create_dir_all(&note).unwrap();
    std::fs::write(note.join("old.md"), "old").unwrap();
    assert_eq!(nier::services::upkeep::remove_old_handoffs(&r.env.state).await.unwrap(), 1, "inside the topics folder");
}

#[tokio::test]
async fn after_the_link_is_pointed_elsewhere_the_topic_keeps_its_path_and_is_found_through_the_new_target() {
    let r = rig().await;
    let id = r.topic("gamma").await;
    let written = r.one.join(format!("topics/{id}"));
    std::fs::create_dir_all(r.disk.join("private")).unwrap();
    std::fs::write(&r.env.state.config.private_paths_file, format!("{}\n", r.one.join("private").display())).unwrap();
    let forms = async || nier::services::redact::live_paths(&r.env.state).await.into_iter().map(PathBuf::from).collect::<Vec<_>>();
    let before = r.disk.join("private");
    assert!(forms().await.contains(&before));

    let moved = r.disk.with_file_name("moved");
    std::fs::rename(&r.disk, &moved).unwrap();
    std::fs::remove_file(&r.one).unwrap();
    symlink(&moved, &r.one).unwrap();

    assert_eq!(r.targets(&[moved.join(format!("topics/{id}"))]).await, [Some(id)]);
    assert_eq!(Path::new(&r.stored(id).await), written);
    tokio::time::sleep(LATER).await;
    let after = forms().await;
    for hidden in [before, moved.join("private"), r.one.join("private")] {
        assert!(after.contains(&hidden), "{}: {after:?}", hidden.display());
    }
    let scan = nier::services::transcripts::private_forms(&r.env.state).await.unwrap();
    assert_eq!(scan.into_iter().map(PathBuf::from).collect::<Vec<_>>(), after, "the scan hides the same");
    let projects = r.one.join("projects");
    assert_eq!(project_dir(&projects, &written), projects.join(project_dir_name(&moved.join(format!("topics/{id}")))));
}

#[tokio::test]
async fn a_session_at_the_real_path_is_among_the_sessions_of_the_topic() {
    let r = rig().await;
    let id = r.topic("gamma").await;
    sqlx::query("INSERT INTO transcripts (engine, session_id, path, start_cwd, origin, state, started, first_user, scanned) VALUES ('claude-code', 's', 'p', ?, 'terminal', 'unsorted', 1, '[\"hello\"]', 1)")
        .bind(r.disk.join(format!("topics/{id}")).to_str().unwrap())
        .execute(&r.env.state.pool)
        .await
        .unwrap();
    assert_eq!(nier::db::sort::first_user_of_topic(&r.env.state.pool, id, 5).await.unwrap(), ["hello"]);
}

#[tokio::test]
async fn trust_is_read_and_written_by_the_real_path() {
    let r = rig().await;
    let config = &r.env.state.config;
    let trusted = json!({"hasTrustDialogAccepted": true});
    let projects = json!({r.disk.join("topics").to_str().unwrap(): trusted, r.disk.join("scratch").to_str().unwrap(): trusted});
    std::fs::write(&config.claude_json_path, json!({ "projects": projects }).to_string()).unwrap();
    assert_eq!(folder_trust::missing(&config.claude_json_path, &folder_trust::required(config)).unwrap(), Vec::<String>::new());
    folder_trust::ensure(&config.claude_json_path, config.repos_dir.to_str().unwrap(), false, Duration::ZERO).unwrap();
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&config.claude_json_path).unwrap()).unwrap();
    assert!(written["projects"].get(r.disk.join("repos").to_str().unwrap()).is_some(), "{written}");
}

#[tokio::test]
async fn claude_code_and_pi_are_looked_up_under_the_real_folder() {
    let r = rig().await;
    std::fs::create_dir_all(r.disk.join("topics/1")).unwrap();
    let (written, real) = (r.one.join("topics/1"), r.disk.join("topics/1"));
    assert_eq!(project_dir(&r.one, &written), r.one.join(project_dir_name(&real)));
    use nier::engine::pi::transcript::session_dir;
    assert_eq!(session_dir(&r.one, &written), session_dir(&r.one, &real));
}

#[tokio::test]
async fn rules_hold_in_both_spellings() {
    let r = rig().await;
    std::fs::create_dir_all(r.disk.join("topics/1")).unwrap();
    let settings = settings_json(Path::new("/n"), &r.one.join("topics/1"), &[], &[], &[], &[], nier::config::PermissionJudge::Nier);
    for root in [&r.one, &r.disk] {
        assert!(settings.contains(&format!("Edit(/{}/topics/1/handoffs/**)", root.display())), "{settings}");
    }
    r.topic("gamma").await;
    nier::services::topics::ensure_chat(&r.env.state).await.unwrap();
    let chat = nier::db::topics::list_topics(&r.env.state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    let rules = nier::services::chat_guard::confine(&r.env.state, &chat).await.unwrap().unwrap();
    for root in [&r.one, &r.disk] {
        assert!(rules.contains(&format!("Edit(/{}/repos/**)", root.display())), "{rules:?}");
    }
    let rules = secret_deny_rules(&[r.one.join("state/client-token")], Some(&r.one));
    for wanted in [format!("Read(/{}/state/client-token)", r.disk.display()), format!("Bash(*{}/state/client-token*)", r.one.display()), "Bash(*~/state/client-token*)".into()] {
        assert!(rules.contains(&wanted), "{wanted} not in {rules:?}");
    }
}

#[tokio::test]
async fn chat_may_write_its_folder_when_another_link_leads_above_it() {
    let r = rig_with(|c, root| c.repos_dir = root.join("two")).await;
    nier::services::topics::ensure_chat(&r.env.state).await.unwrap();
    let chat = nier::db::topics::list_topics(&r.env.state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    std::fs::create_dir_all(&chat.folder).unwrap();
    let own = std::fs::canonicalize(&chat.folder).unwrap();
    let rules = nier::services::chat_guard::confine(&r.env.state, &chat).await.unwrap().unwrap();
    let held: Vec<&String> = rules.iter().filter(|rule| rule.strip_prefix("Edit(/").and_then(|p| p.strip_suffix("/**)")).is_some_and(|p| std::fs::canonicalize(p).is_ok_and(|dir| own.starts_with(dir)))).collect();
    assert!(held.is_empty(), "{held:?}");
}

#[tokio::test]
async fn cost_with_500_topics_reached_through_a_link() {
    let r = rig().await;
    let state = &r.env.state;
    for n in 0..500 {
        let t = nier::db::topics::create_in(&state.pool, &format!("topic {n}"), "task", &state.config.topics_dir, "auto", "claude-code", 1).await.unwrap();
        std::fs::create_dir_all(&t.folder).unwrap();
    }
    nier::services::topics::ensure_chat(state).await.unwrap();
    let chat = nier::db::topics::list_topics(&state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    std::fs::write(&state.config.private_paths_file, (0..5).map(|n| format!("{}/private-{n}\n", r.one.display())).collect::<String>()).unwrap();

    let started = Instant::now();
    let pages: Vec<PathBuf> = (0..20).map(|n| r.disk.join(format!("elsewhere/{n}"))).collect();
    r.targets(&pages).await;
    println!("cost: todo import of 20 pages of folders no topic has: {:?}", started.elapsed());
    let started = Instant::now();
    nier::services::chat_guard::confine(state, &chat).await.unwrap();
    println!("cost: rules of one Chat worker start: {:?}", started.elapsed());
    nier::services::redact::live_paths(state).await;
    let started = Instant::now();
    for _ in 0..1000 {
        nier::services::redact::live_paths(state).await;
    }
    println!("cost: per stored event, 5 private paths: {:?}", started.elapsed() / 1000);
    let mut again = Duration::ZERO;
    for _ in 0..5 {
        tokio::time::sleep(LATER).await;
        let started = Instant::now();
        nier::services::redact::live_paths(state).await;
        again += started.elapsed();
    }
    println!("cost: an event that asks the disk again: {:?}", again / 5);
    let started = Instant::now();
    for id in 1..=100 {
        nier::db::sort::first_user_of_topic(&state.pool, id, 5).await.unwrap();
    }
    println!("cost: sessions of one topic: {:?}", started.elapsed() / 100);
}

/// A private folder listed through the link `Media`, with the thread its events go to.
struct Private {
    env: common::Env,
    thread: i64,
    link: PathBuf,
    disk: PathBuf,
}

async fn private(mounted: bool) -> Private {
    let env = common::env_with(|_| {}).await;
    let root = env.dir.path().canonicalize().unwrap();
    let (link, disk) = (root.join("Media"), root.join("mnt/disk/Media"));
    if mounted {
        std::fs::create_dir_all(&disk).unwrap();
    }
    symlink(&disk, &link).unwrap();
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", link.display())).unwrap();
    let (_, topic) = env.call("POST", "/api/topics", Some(json!({"name": "gamma", "kind": "task"}))).await;
    let thread = sqlx::query_scalar("SELECT id FROM threads WHERE topic_id = ?").bind(topic["id"].as_i64()).fetch_one(&env.state.pool).await.unwrap();
    Private { env, thread, link, disk }
}

impl Private {
    /// Whether an event naming `folder` is stored without it.
    async fn hides(&self, folder: &Path) -> bool {
        let body = json!({"text": format!("see {}/a.txt", folder.display())});
        let line = nier::services::conversation::Append { thread_id: self.thread, kind: "assistant_text", role: "assistant", body, internal: false, source_uuid: None, ts: None };
        let stored = nier::services::conversation::append(&self.env.state, line).await.unwrap().unwrap();
        stored.body["text"].as_str().unwrap().contains("[private]")
    }
}

/// Longer than what is known of the private paths is kept.
const LATER: Duration = Duration::from_millis(1100);

#[tokio::test]
async fn a_private_folder_stays_hidden_when_its_disk_goes_away() {
    let p = private(true).await;
    assert!(p.hides(&p.disk).await, "control: mounted");
    std::fs::rename(p.disk.parent().unwrap(), p.disk.parent().unwrap().with_file_name("off")).unwrap();
    tokio::time::sleep(LATER).await;
    assert!(p.hides(&p.link).await, "as written");
    assert!(p.hides(&p.disk).await, "where the link still points");
}

#[tokio::test]
async fn a_private_folder_is_hidden_when_its_disk_was_never_there() {
    let p = private(false).await;
    assert!(p.hides(&p.disk).await, "where the link points");
}

#[tokio::test]
async fn a_private_folder_stays_hidden_where_it_was_after_its_link_moves() {
    let p = private(true).await;
    assert!(p.hides(&p.disk).await, "control");
    let other = p.link.with_file_name("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::remove_file(&p.link).unwrap();
    symlink(&other, &p.link).unwrap();
    tokio::time::sleep(LATER).await;
    assert!(p.hides(&other).await, "new target");
    assert!(p.hides(&p.disk).await, "old target, files still there");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn private_paths_are_not_looked_up_by_the_thread_that_serves() {
    // /proc/thread-self leads to a folder named after whichever thread follows it.
    let mine = std::fs::canonicalize("/proc/thread-self").unwrap();
    let p = private(true).await;
    std::fs::write(&p.env.state.config.private_paths_file, format!("{}\n/proc/thread-self\n", p.link.display())).unwrap();
    assert!(p.hides(&p.disk).await, "control: the list is followed");
    assert!(!p.hides(&mine).await, "the serving thread looked the paths up");
}

async fn export_import(through_link: bool) {
    let (home, disk, there) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let real = disk.path().canonicalize().unwrap().join("topics");
    std::fs::create_dir_all(real.join("1/in")).unwrap();
    symlink(&real, home.path().join("linked")).unwrap();
    let mut cfg = nier::config::Config::for_dir(home.path());
    cfg.topics_dir = if through_link { home.path().join("linked") } else { real.clone() };
    let pool = nier::db::connect(&cfg.db_path).await.unwrap();
    let project = cfg.claude_projects_dir.join(project_dir_name(&real.join("1")));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("s1.jsonl"), format!("{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":\"hi\"}}\n", real.join("1").display())).unwrap();
    for sql in [
        format!("INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (1, 'alpha', 'task', 'active', '{}', 100, 200)", cfg.topics_dir.join("1").display()),
        "INSERT INTO threads (id, topic_id, title, depth, created, engine) VALUES (10, 1, 'Main', 0, 100, 'claude-code')".into(),
        format!("INSERT INTO transcripts (id, engine, session_id, agent_id, path, start_cwd, origin, state, topic_id, thread_id, started, scanned) VALUES (5, 'claude-code', 's1', '', '{}/s1.jsonl', '{}', 'nier', 'linked', 1, 10, 100, 100)", project.display(), real.join("1").display()),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&pool).await.unwrap();
    }
    let out = home.path().join("bundle.tar");
    nier::services::topic_export::run(&cfg, &nier::services::topic_export::ExportOpts { topics: vec![1], out: out.clone(), force: false, with_scratch: false, home: home.path().into() }).await.unwrap();
    let to = nier::config::Config::for_dir(there.path());
    let tpool = nier::db::connect(&to.db_path).await.unwrap();
    let report = nier::services::topic_import::run(&to, &nier::services::topic_import::ImportOpts { bundle: out, dry_run: false, home: there.path().into() }).await.unwrap();
    let folder = to.topics_dir.join(report.topics[0].1.to_string());
    let (path, cwd): (String, String) = sqlx::query_as("SELECT path, start_cwd FROM transcripts").fetch_one(&tpool).await.unwrap();
    assert_eq!(Path::new(&cwd), folder, "the folder the session is resumed from");
    assert_eq!(Path::new(&path), project_dir(&to.claude_projects_dir, &folder).join("s1.jsonl"), "where the resumed session is looked for");
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!("\"cwd\":\"{}\"", folder.display())));
}

#[tokio::test]
async fn a_bundle_of_a_plain_topics_folder_is_resumed_after_import() {
    export_import(false).await;
}

#[tokio::test]
async fn a_bundle_of_a_linked_topics_folder_is_resumed_after_import() {
    export_import(true).await;
}

#[tokio::test]
async fn chat_may_write_its_own_folder_when_a_denied_folder_holds_the_link() {
    let disk = tempfile::tempdir().unwrap();
    let env = common::env_with(|c| {
        let root = c.topics_dir.parent().unwrap().to_path_buf();
        symlink(disk.path(), root.join("cache")).unwrap();
        c.topics_dir = root.join("cache/topics");
        c.scratch_dir = root.join("cache/scratch");
        c.repos_dir = root;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let chat = nier::db::topics::list_topics(&env.state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    let rules = nier::services::chat_guard::confine(&env.state, &chat).await.unwrap().unwrap();
    let held: Vec<_> = rules.iter().filter_map(|r| r.strip_prefix("Edit(/")?.strip_suffix("/**)")).filter(|p| Path::new(&chat.folder).starts_with(p)).collect();
    assert!(held.is_empty(), "{} is under {held:?}", chat.folder);
}

#[tokio::test]
async fn an_unguarded_chat_writing_its_own_folder_by_another_path_is_not_reported() {
    let r = rig().await;
    let other = r.topic("gamma").await;
    nier::services::topics::ensure_chat(&r.env.state).await.unwrap();
    let chat = nier::db::topics::list_topics(&r.env.state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    std::fs::create_dir_all(&chat.folder).unwrap();
    let thread: i64 = sqlx::query_scalar("SELECT id FROM threads WHERE topic_id = ?").bind(chat.id).fetch_one(&r.env.state.pool).await.unwrap();
    let theirs = r.disk.join(format!("topics/{other}/a.md"));
    let written = [r.disk.join(format!("topics/{}/notes.md", chat.id)), r.two.join(format!("scratch/{}/x", chat.id)), theirs.clone()];
    for (n, path) in written.iter().enumerate() {
        let body = json!({"id": n.to_string(), "name": "Write", "input": {"file_path": path}});
        nier::services::conversation::append(&r.env.state, nier::services::conversation::Append { thread_id: thread, kind: "tool_call", role: "assistant", body, internal: false, source_uuid: None, ts: None }).await.unwrap();
    }
    nier::services::chat_guard::after_turn(&r.env.state, thread, "codex", 0).await;
    let said: String = sqlx::query_scalar("SELECT json_extract(body_json, '$.text') FROM events WHERE thread_id = ? AND kind = 'notice'").bind(thread).fetch_one(&r.env.state.pool).await.unwrap();
    assert!(said.starts_with(&format!("Chat did topic work here: write {}. ", theirs.display())), "{said}");
}
