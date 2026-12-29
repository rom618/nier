//! The configured folders reached through a link, as when ~/.cache was moved to another disk.
#![cfg(unix)]
mod common;
use nier::engine::claude_code::adapter::secret_deny_rules;
use nier::engine::claude_code::transcript::project_dir_name;
use nier::services::folder_trust;
use serde_json::json;
use std::path::{Path, PathBuf};

/// `linked` is a link to `disk`, and the three folders are configured through it.
async fn rig() -> (common::Env, PathBuf, PathBuf) {
    let env = common::env_with(|c| {
        let root = c.topics_dir.parent().unwrap().to_path_buf();
        std::fs::create_dir(root.join("disk")).unwrap();
        std::os::unix::fs::symlink(root.join("disk"), root.join("linked")).unwrap();
        c.topics_dir = root.join("linked/topics");
        c.scratch_dir = root.join("linked/scratch");
        c.repos_dir = root.join("linked/repos");
        c.todo_owner = "sam".into();
        *c = c.clone().resolved();
    })
    .await;
    let linked = env.dir.path().join("linked");
    let disk = env.dir.path().canonicalize().unwrap().join("disk");
    (env, linked, disk)
}

async fn topic(env: &common::Env, name: &str) -> i64 {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    t["id"].as_i64().unwrap()
}

#[tokio::test]
async fn the_trust_claude_code_gave_the_real_folders_counts() {
    let (env, _, disk) = rig().await;
    let config = &env.state.config;
    let trusted = json!({"hasTrustDialogAccepted": true});
    let projects = json!({disk.join("topics").to_str().unwrap(): trusted, disk.join("scratch").to_str().unwrap(): trusted});
    std::fs::write(&config.claude_json_path, json!({ "projects": projects }).to_string()).unwrap();
    assert_eq!(folder_trust::missing(&config.claude_json_path, &folder_trust::required(config)).unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn rows_written_through_the_link_get_the_real_path_and_its_claude_project_folder() {
    let (env, linked, disk) = rig().await;
    let id = topic(&env, "gamma").await;
    let old = linked.join(format!("topics/{id}")).to_string_lossy().into_owned();
    for sql in ["UPDATE topics SET folder = ?1 WHERE id = ?2", "UPDATE topic_folders SET path = ?1 WHERE topic_id = ?2"] {
        sqlx::query(sql).bind(&old).bind(id).execute(&env.state.pool).await.unwrap();
    }
    for _ in 0..2 {
        nier::db::topics::respell_folders(&env.state.pool, &env.state.config.linked).await.unwrap();
    }
    let folder = nier::db::topics::get_topic(&env.state.pool, id).await.unwrap().unwrap().folder;
    let real = disk.join(format!("topics/{id}"));
    assert_eq!(Path::new(&folder), real);
    assert_eq!(project_dir_name(Path::new(&folder)), project_dir_name(&real));
    assert!(nier::db::topics::folders_of(&env.state.pool, id).await.unwrap().iter().any(|f| f.kind == "current" && Path::new(&f.path) == real));
}

#[tokio::test]
async fn a_private_path_written_through_the_link_hides_both_spellings() {
    let (env, linked, disk) = rig().await;
    std::fs::create_dir(disk.join("private")).unwrap();
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", linked.join("private").display())).unwrap();
    let forms = nier::services::transcripts::private_forms(&env.state).unwrap();
    for spelling in [linked.join("private"), disk.join("private")] {
        assert!(forms.iter().any(|f| Path::new(f) == spelling), "{forms:?}");
    }
}

#[tokio::test]
async fn deny_rules_name_the_real_location() {
    let (env, linked, disk) = rig().await;
    topic(&env, "gamma").await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let chat = nier::db::topics::list_topics(&env.state.pool).await.unwrap().into_iter().find(|t| t.kind == "chat").unwrap();
    let rules = nier::services::chat_guard::confine(&env.state, &chat).await.unwrap().unwrap();
    assert!(rules.contains(&format!("Edit(/{}/**)", disk.join("repos").display())), "{rules:?}");

    let rules = secret_deny_rules(&[linked.join("state/client-token")], Some(&linked));
    for wanted in [format!("Read(/{}/state/client-token)", disk.display()), format!("Bash(*{}/state/client-token*)", linked.display()), "Bash(*~/state/client-token*)".into()] {
        assert!(rules.contains(&wanted), "{wanted} not in {rules:?}");
    }
}

#[tokio::test]
async fn a_todo_page_naming_a_topic_folder_by_either_spelling_is_that_topics() {
    let (env, linked, disk) = rig().await;
    let id = topic(&env, "gamma").await;
    let pages = env.state.config.docs_repos[0].join("topics");
    std::fs::create_dir_all(&pages).unwrap();
    for (name, root) in [("through-the-link", &linked), ("real", &disk)] {
        let page = format!("---\nname: {name}\nfolder: {}/topics/{id}\nowner: shared\n---\n\n## Open\n\n- [ ] item of {name}\n", root.display());
        std::fs::write(pages.join(format!("{name}.md")), page).unwrap();
    }
    let (status, report) = env.call("POST", "/api/todo/import", Some(json!({"dry_run": true, "map": {}}))).await;
    assert_eq!(status.as_u16(), 200, "{report}");
    let targets: Vec<_> = report["lines"].as_array().unwrap().iter().map(|l| l["target"]["topic_id"].as_i64()).collect();
    assert_eq!(targets, [Some(id), Some(id)], "{report}");
}
