mod common;
use nier::config::{ReaderKind, ReaderRepo};
use serde_json::json;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

async fn env_with_repos() -> common::Env {
    let env = common::env().await;
    let (packages, docs) = (root(&env, "catalog"), root(&env, "docs"));
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packages"), &packages);
    write(&packages, ".git/config.md", "secret\n");

    write(&docs, "topics/ci.md", "---\nname: ci\nsummary: CI and deploys\nstatus: active\n---\n# CI\nauto deploy with runners\n");
    write(&docs, "topics/old.md", "---\nname: old\nsummary: finished\nstatus: done\n---\nbody\n");
    write(&docs, "topics/big/index.md", "---\nname: big\nsummary: a folder topic\nstatus: dormant\n---\n# Big\nsee [other](other.md)\n");
    write(&docs, "topics/big/other.md", "# Other page\nneedle in a haystack\n");
    write(&docs, "topics/big/archive.md", "# Archive\n");
    write(&docs, "topics/.hidden.md", "x\n");
    write(&docs, "machines/nas.md", "# Nas\n");
    write(&docs, "notes.txt", "plain\n");
    env
}

fn root(env: &common::Env, name: &str) -> std::path::PathBuf {
    env.state.config.reader_repos.iter().find(|r| r.name == name).unwrap().root.clone()
}

#[tokio::test]
async fn reader_lists_only_the_configured_repos_with_their_kind() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/repos", None).await;
    assert_eq!(s, 200);
    assert_eq!(v, json!([{"name": "catalog", "available": true, "kind": "packages"}, {"name": "docs", "available": true, "kind": "docs"}]));
    for other in ["etc", "home", "x", "..", "topics"] {
        let (s, _) = env.call("GET", &format!("/api/reader/{other}/index"), None).await;
        assert_eq!(s, 404, "{other}");
        let (s, _) = env.call("GET", &format!("/api/reader/{other}/page?path=a.md"), None).await;
        assert_eq!(s, 404, "{other}");
    }
}

#[tokio::test]
async fn reader_requires_the_client_token() {
    let env = env_with_repos().await;
    let (s, _) = env.call_with("GET", "/api/reader/catalog/index", None, &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn packages_index_groups_by_category_with_tags_and_pages_in_reading_order() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/catalog/index", None).await;
    assert_eq!(s, 200);
    let sections = v["sections"].as_array().unwrap();
    let heads: Vec<(&str, &str, usize)> = sections.iter().map(|x| (x["id"].as_str().unwrap(), x["title"].as_str().unwrap(), x["entries"].as_array().unwrap().len())).collect();
    assert_eq!(heads, [("agents", "Agents", 3), ("development", "Development", 1), ("other", "Other", 1)]);
    let agents: Vec<&str> = sections[0]["entries"].as_array().unwrap().iter().map(|e| e["title"].as_str().unwrap()).collect();
    assert_eq!(agents, ["Alpha rules", "Beta agents", "Delta work"]);
    let alpha = &sections[0]["entries"][0];
    assert_eq!(alpha["path"], "alpha/package.yaml");
    assert_eq!(alpha["summary"], "The working rules shared by every session: look at the pictures before reasoning, prove before concluding.");
    assert_eq!(alpha["audience"], "everyone");
    assert_eq!(alpha["tools"], json!([]));
    assert_eq!(alpha["children"], json!([{"path": "alpha/instructions.md", "title": "Rules given to agents", "summary": null}]));
    let beta = &sections[0]["entries"][1];
    assert_eq!(beta["tools"], json!(["Claude Code", "Codex", "pi"]));
    assert_eq!(beta["children"][1]["path"], "beta/tools/claude-code/agents/helper.md");
    assert_eq!(beta["children"][1]["title"], "Agent: helper");
    assert_eq!(beta["children"][1]["summary"], "Helper agent on another model family: only when the person asked for it.");
    let delta = &sections[0]["entries"][2];
    let kids: Vec<&str> = delta["children"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(kids, ["delta/README.md", "delta/tools/codex/skills/delta-work/SKILL.md"]);
    let gamma = &sections[1]["entries"][0];
    assert_eq!(gamma["audience"], "tech, ops");
    assert_eq!(gamma["tools"], json!(["All tools"]));
    assert_eq!(gamma["children"], json!([
        {"path": "gamma/README.md", "title": "What it does", "summary": null},
        {"path": "gamma/skills/ssh/SKILL.md", "title": "Skill: ssh", "summary": "Run commands over SSH on a test host, read only by default: logs, services, disk."},
    ]));
    let broken = &sections[2]["entries"][0];
    assert_eq!(broken["title"], "broken");
    assert!(broken["summary"].as_str().unwrap().starts_with("package.yaml could not be read"), "{broken}");
    let all = v.to_string();
    for absent in ["notapackage", ".cache", "Hidden", "noskill", "settings.json", "references"] {
        assert!(!all.contains(absent), "{absent}");
    }
}

#[tokio::test]
async fn package_overview_page_shows_its_facts_and_links_its_pages() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/catalog/page?path=gamma/package.yaml", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Gamma tools");
    assert_eq!(v["front"]["name"], "gamma");
    assert!(v["front"]["summary"].as_str().unwrap().starts_with("The reference pages of the gamma setup"));
    let text = v["text"].as_str().unwrap();
    assert!(text.contains("- Who it is for: tech, ops\n- Works with: All tools\n"), "{text}");
    assert!(text.contains("- [What it does](README.md)\n- [Skill: ssh](skills/ssh/SKILL.md): Run commands"), "{text}");
    let (_, v) = env.call("GET", "/api/reader/catalog/page?path=beta/package.yaml", None).await;
    assert!(v["text"].as_str().unwrap().contains("- Needs the packages: epsilon\n"));
    for (bad, status) in [("notapackage/package.yaml", 404), ("missing/package.yaml", 404), ("gamma/skills/package.yaml", 404), ("../package.yaml", 400), (".cache/package.yaml", 400)] {
        let (s, _) = env.call("GET", &format!("/api/reader/catalog/page?path={bad}"), None).await;
        assert_eq!(s, status, "{bad}");
    }
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=gamma/package.yaml", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn packages_pages_split_a_folded_front_matter_and_carry_the_package_label() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/catalog/page?path=gamma/skills/ssh/SKILL.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Gamma tools · Skill: ssh");
    assert_eq!(v["front"]["name"], "ssh");
    assert_eq!(v["front"]["summary"], "Run commands over SSH on a test host, read only by default: logs, services, disk.");
    assert!(v["text"].as_str().unwrap().starts_with("\n# SSH"));
    let (_, v) = env.call("GET", "/api/reader/catalog/page?path=alpha/instructions.md", None).await;
    assert_eq!(v["title"], "Alpha rules · Rules given to agents");
    assert!(v["front"].is_null());
    let (_, v) = env.call("GET", "/api/reader/catalog/page?path=gamma/skills/ssh/references/hosts.md", None).await;
    assert_eq!(v["title"], "Gamma tools · Test hosts");
    let (_, v) = env.call("GET", "/api/reader/catalog/page?path=notapackage/README.md", None).await;
    assert_eq!(v["title"], "Not a package");
}

#[tokio::test]
async fn packages_search_matches_label_description_and_page_text() {
    let env = env_with_repos().await;
    let (_, v) = env.call("GET", "/api/reader/catalog/search?q=zanzibar", None).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["path"], "gamma/skills/ssh/references/hosts.md");
    assert_eq!(v[0]["title"], "Gamma tools · Test hosts");
    let (_, v) = env.call("GET", "/api/reader/catalog/search?q=delta%20work", None).await;
    let found: Vec<(&str, &str)> = v.as_array().unwrap().iter().map(|h| (h["path"].as_str().unwrap(), h["title"].as_str().unwrap())).collect();
    assert_eq!(found, [
        ("delta/README.md", "Delta work · What it does"),
        ("delta/package.yaml", "Delta work"),
        ("delta/tools/codex/skills/delta-work/SKILL.md", "Delta work · Skill: delta-work"),
    ]);
    let (_, v) = env.call("GET", "/api/reader/catalog/search?q=home-made%20loop", None).await;
    assert_eq!(v, json!([{"path": "delta/package.yaml", "title": "Delta work", "snippet": "Wait for a long job without a home-made loop.", "score": 10}]));
    let (_, v) = env.call("GET", "/api/reader/catalog/search?q=main%20thread", None).await;
    assert_eq!(v[0]["path"], "beta/instructions.md");
    assert_eq!(v[0]["title"], "Beta agents · Rules given to agents");
    let (_, v) = env.call("GET", "/api/reader/catalog/search?q=secret", None).await;
    assert_eq!(v, json!([]));
}

#[tokio::test]
async fn packages_have_no_log_and_refresh_only_rereads() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/catalog/log", None).await;
    assert_eq!(s, 200);
    assert_eq!(v, json!([]));
    let (s, v) = env.call("POST", "/api/reader/catalog/refresh", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["ok"], true);
    write(&root(&env, "catalog"), "epsilon/package.yaml", "label: Epsilon\ncategory: agents\n");
    let (_, v) = env.call("GET", "/api/reader/catalog/index", None).await;
    assert_eq!(v["sections"][0]["entries"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn symlinked_packages_and_package_files_are_not_listed() {
    let env = env_with_repos().await;
    let outside = env.dir.path().join("outside");
    write(&outside, "package.yaml", "label: Outside\ncategory: agents\n");
    write(&outside, "SKILL.md", "---\nname: outsider\n---\n");
    let r = root(&env, "catalog");
    common::symlink_dir(&outside, &r.join("link"));
    std::fs::create_dir_all(r.join("fake")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("package.yaml"), r.join("fake/package.yaml")).unwrap();
    std::fs::create_dir_all(r.join("alpha/skills/outsider")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("SKILL.md"), r.join("alpha/skills/outsider/SKILL.md")).unwrap();
    let (_, v) = env.call("GET", "/api/reader/catalog/index", None).await;
    let all = v.to_string();
    assert!(!all.contains("Outside") && !all.contains("outsider") && !all.contains("fake"), "{all}");
    for p in ["link/package.yaml", "fake/package.yaml"] {
        let (s, _) = env.call("GET", &format!("/api/reader/catalog/page?path={p}"), None).await;
        assert_eq!(s, 404, "{p}");
    }
}

#[tokio::test]
async fn docs_index_reads_front_matter_orders_by_status_and_lists_folder_pages() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/docs/index", None).await;
    assert_eq!(s, 200);
    let entries = v["sections"][0]["entries"].as_array().unwrap();
    let titles: Vec<&str> = entries.iter().map(|e| e["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["ci", "big", "old"]);
    assert_eq!(entries[0]["summary"], "CI and deploys");
    assert_eq!(entries[0]["status"], "active");
    assert_eq!(entries[1]["path"], "topics/big/index.md");
    assert_eq!(entries[1]["status"], "dormant");
    let kids: Vec<&str> = entries[1]["children"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(kids, ["topics/big/archive.md", "topics/big/other.md"]);
    assert_eq!(entries[1]["children"][1]["title"], "Other page");
}

#[tokio::test]
async fn page_returns_text_without_front_matter() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/docs/page?path=topics/ci.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "ci");
    assert_eq!(v["front"]["summary"], "CI and deploys");
    assert_eq!(v["text"], "# CI\nauto deploy with runners\n");
    let (s, v) = env.call("GET", "/api/reader/docs/page?path=machines/nas.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Nas");
    assert!(v["front"].is_null());
}

#[tokio::test]
async fn page_refuses_escapes_hidden_and_non_markdown() {
    let env = env_with_repos().await;
    let secret = env.dir.path().join("outside.md");
    std::fs::write(&secret, "outside secret").unwrap();
    for bad in ["../outside.md", "topics/../../outside.md", "/etc/passwd.md", ".git/config.md", "topics/.hidden.md", "%2e%2e/outside.md", "topics//ci.md", ""] {
        let (s, v) = env.call("GET", &format!("/api/reader/catalog/page?path={bad}"), None).await;
        assert!(s == 400 || s == 404, "{bad}: {s}");
        assert!(!v.to_string().contains("outside secret"), "{bad}");
    }
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=../outside.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/catalog/page?path=.git/config.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=topics/.hidden.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=notes.txt", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/catalog/page?path=gamma/skills/ssh/scripts/hosts.py", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=topics/missing.md", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=topics", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn page_refuses_symlinks_leaving_the_root_and_into_hidden_dirs() {
    let env = env_with_repos().await;
    let outside = env.dir.path().join("outside.md");
    std::fs::write(&outside, "outside secret").unwrap();
    let ov = root(&env, "docs");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, ov.join("topics/leak.md")).unwrap();
    common::symlink_dir(env.dir.path(), &ov.join("topics/dirleak"));
    let packages = root(&env, "catalog");
    #[cfg(unix)]
    std::os::unix::fs::symlink(packages.join(".git/config.md"), ov.join("topics/hiddenleak.md")).ok();
    write(&ov, ".git/inner.md", "hidden inner");
    #[cfg(unix)]
    std::os::unix::fs::symlink(ov.join(".git/inner.md"), ov.join("topics/inner.md")).unwrap();
    let refused: &[&str] = if cfg!(unix) { &["topics/leak.md", "topics/dirleak/outside.md", "topics/inner.md"] } else { &["topics/dirleak/outside.md"] };
    for p in refused {
        let (s, v) = env.call("GET", &format!("/api/reader/docs/page?path={p}"), None).await;
        assert_eq!(s, 400, "{p}");
        assert!(!v.to_string().contains("secret"));
    }
    let (_, idx) = env.call("GET", "/api/reader/docs/index", None).await;
    let paths = idx.to_string();
    assert!(!paths.contains("leak"), "{paths}");
    assert!(!paths.contains("inner"), "{paths}");
    let (_, hits) = env.call("GET", "/api/reader/docs/search?q=secret", None).await;
    assert_eq!(hits, json!([]));
}

#[cfg(unix)]
#[tokio::test]
async fn page_inside_the_repo_through_a_symlink_is_allowed() {
    let env = env_with_repos().await;
    let ov = root(&env, "docs");
    std::os::unix::fs::symlink(ov.join("topics/ci.md"), ov.join("machines/alias.md")).unwrap();
    let (s, v) = env.call("GET", "/api/reader/docs/page?path=machines/alias.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "ci");
}

#[tokio::test]
async fn page_over_one_megabyte_is_refused() {
    let env = env_with_repos().await;
    let ov = root(&env, "docs");
    write(&ov, "topics/huge.md", &"x".repeat(1024 * 1024 + 1));
    write(&ov, "topics/edge.md", &"y".repeat(1024 * 1024));
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=topics/huge.md", None).await;
    assert_eq!(s, 413);
    let (s, v) = env.call("GET", "/api/reader/docs/page?path=topics/edge.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["size"], 1024 * 1024);
}

#[tokio::test]
async fn hidden_files_and_directories_are_not_listed_or_searched() {
    let env = env_with_repos().await;
    let (_, v) = env.call("GET", "/api/reader/docs/index", None).await;
    assert!(!v.to_string().contains("hidden"));
    let (_, hits) = env.call("GET", "/api/reader/catalog/search?q=secret", None).await;
    assert_eq!(hits, json!([]));
}

#[tokio::test]
async fn search_matches_file_name_title_and_text() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/docs/search?q=needle", None).await;
    assert_eq!(s, 200);
    assert_eq!(v[0]["path"], "topics/big/other.md");
    assert!(v[0]["snippet"].as_str().unwrap().contains("needle in a haystack"));
    let (_, v) = env.call("GET", "/api/reader/docs/search?q=nas", None).await;
    assert_eq!(v[0]["path"], "machines/nas.md");
    let (_, v) = env.call("GET", "/api/reader/docs/search?q=CI%20and", None).await;
    assert_eq!(v[0]["path"], "topics/ci.md");
    let (_, v) = env.call("GET", "/api/reader/docs/search?q=a", None).await;
    assert_eq!(v, json!([]));
    let (_, v) = env.call("GET", "/api/reader/docs/search?q=zzzznothing", None).await;
    assert_eq!(v, json!([]));
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[tokio::test]
async fn log_lists_recent_commits_and_is_empty_without_git() {
    let env = env_with_repos().await;
    let ov = root(&env, "docs");
    let (_, v) = env.call("GET", "/api/reader/docs/log", None).await;
    assert_eq!(v, json!([]));
    git(&ov, &["init", "-q"]);
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "first commit"]);
    write(&ov, "topics/new.md", "x\n");
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "second commit"]);
    let (s, v) = env.call("GET", "/api/reader/docs/log", None).await;
    assert_eq!(s, 200);
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["subject"], "second commit");
    assert!(list[0]["date"].as_i64().unwrap() > 1_600_000_000_000);
    assert!(!list[0]["hash"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn refresh_pulls_fast_forward_and_reports_failures_without_an_error_status() {
    let env = env_with_repos().await;
    let (s, v) = env.call("POST", "/api/reader/docs/refresh", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["ok"], false);
    assert!(!v["outcome"].as_str().unwrap().is_empty());
    let base = env.dir.path().join("remote");
    std::fs::create_dir_all(&base).unwrap();
    let origin = base.join("origin.git");
    git(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    let ov = root(&env, "docs");
    git(&ov, &["init", "-q"]);
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "one"]);
    git(&ov, &["branch", "-M", "main"]);
    git(&ov, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&ov, &["push", "-q", "-u", "origin", "main"]);
    let other = base.join("other");
    git(&base, &["clone", "-q", origin.to_str().unwrap(), other.to_str().unwrap()]);
    write(&other, "topics/pulled.md", "# Pulled\n");
    git(&other, &["add", "-A"]);
    git(&other, &["commit", "-q", "-m", "two"]);
    git(&other, &["push", "-q"]);
    let (s, _) = env.call("GET", "/api/reader/docs/page?path=topics/pulled.md", None).await;
    assert_eq!(s, 404);
    let (s, v) = env.call("POST", "/api/reader/docs/refresh", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["ok"], true, "{v}");
    let (s, v) = env.call("GET", "/api/reader/docs/page?path=topics/pulled.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Pulled");
    let (s, _) = env.call("POST", "/api/reader/nope/refresh", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn missing_repo_folder_is_unavailable_and_not_found() {
    let env = common::env_with(|c| c.reader_repos = vec![ReaderRepo { name: "catalog".into(), root: "/nonexistent-packages-root".into(), kind: ReaderKind::Packages }]).await;
    let (_, v) = env.call("GET", "/api/reader/repos", None).await;
    assert_eq!(v[0]["available"], false);
    let (s, _) = env.call("GET", "/api/reader/catalog/index", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/catalog/search?q=abc", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_nier_kind_repo_lists_rules_guidelines_skills_and_tools() {
    let dir = tempfile::tempdir().unwrap();
    let nier = dir.path().join("rules-repo");
    let env = common::env_with(|c| c.reader_repos = vec![ReaderRepo { name: "nier".into(), root: nier.clone(), kind: ReaderKind::Nier }]).await;
    write(&nier, "AGENTS.md", "# Agent rules (nier)\n\nrules\n");
    write(&nier, "guidelines/README.md", "# Guidelines\n\nHow code is written.\n");
    write(&nier, "guidelines/coding.md", "# Coding\n\nWrite tests first.\n");
    write(&nier, "skills/reviewer/SKILL.md", "---\nname: reviewer\ndescription: Reviews issues.\n---\n\n# Reviewer\n");
    write(&nier, "skills/nodoc/notes.md", "no skill file\n");
    write(&nier, "tools/README.md", "# Tools\n\n| Script | Used by |\n|---|---|\n| `guard.sh` | hard blocks |\n");
    write(&nier, "tools/guard.sh", "#!/bin/bash\n");
    write(&nier, "tools/tests/t.sh", "x\n");
    write(&nier, ".git/config.md", "secret\n");
    let (_, repos) = env.call("GET", "/api/reader/repos", None).await;
    assert_eq!(repos, json!([{"name": "nier", "available": true, "kind": "nier"}]));
    let (s, v) = env.call("GET", "/api/reader/nier/index", None).await;
    assert_eq!(s, 200, "{v}");
    let sections = v["sections"].as_array().unwrap();
    let ids: Vec<&str> = sections.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["rules", "guidelines", "skills", "tools"]);
    assert_eq!((sections[0]["entries"][0]["path"].as_str(), sections[0]["entries"][0]["title"].as_str()), (Some("AGENTS.md"), Some("Agent rules (nier)")));
    let g = sections[1]["entries"].as_array().unwrap();
    assert_eq!((g[0]["path"].as_str(), g[1]["summary"].as_str()), (Some("guidelines/README.md"), Some("Write tests first.")));
    let sk = sections[2]["entries"].as_array().unwrap();
    assert_eq!((sk.len(), sk[0]["title"].as_str(), sk[0]["summary"].as_str()), (1, Some("reviewer"), Some("Reviews issues.")));
    let tools = sections[3]["entries"].as_array().unwrap();
    assert_eq!((tools.len(), tools[0]["title"].as_str(), tools[0]["summary"].as_str(), tools[0]["path"].as_str()), (1, Some("guard.sh"), Some("hard blocks"), Some("tools/README.md")));
    let (s, v) = env.call("GET", "/api/reader/nier/page?path=skills/reviewer/SKILL.md", None).await;
    assert_eq!(s, 200, "{v}");
    let (s, _) = env.call("GET", "/api/reader/nier/page?path=.git/config.md", None).await;
    assert_eq!(s, 400);
    let (_, hits) = env.call("GET", "/api/reader/nier/search?q=secret", None).await;
    assert_eq!(hits, json!([]));
}
