#[test]
fn the_mac_workflow_runs_by_hand_or_on_a_next_mac_branch() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/workflows/macos.yml");
    let yaml: yaml_serde::Value = yaml_serde::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let triggers: Vec<_> = yaml["on"].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap()).collect();
    assert_eq!(triggers, ["workflow_dispatch", "push"]);
    assert_eq!(yaml["on"]["push"]["branches"], yaml_serde::from_str::<yaml_serde::Value>("['next/mac**']").unwrap());
}

#[cfg(unix)]
#[test]
fn both_packages_write_notes_that_name_each_prompt_the_version_adds() {
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    for package in ["bin/package", "bin/package-macos"] {
        let script = std::fs::read_to_string(format!("{repo}/{package}")).unwrap();
        assert!(script.contains(r#"bin/release-notes "$build" "$subject" "$commit" > "$out/notes.txt""#), "{package}");
    }
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").current_dir(dir.path()).args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    let commit = |name: &str, title: &str| {
        let prompts = dir.path().join("crates/nier/prompts/updates");
        std::fs::create_dir_all(&prompts).unwrap();
        std::fs::write(prompts.join(format!("{name}.md")), format!("---\ntitle: {title}\n---\n")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", name]);
    };
    git(&["init", "-q"]);
    commit("released", "A question already asked");
    git(&["tag", "v1.0.0"]);
    commit("added", "Sort the old tasks");
    let out = std::process::Command::new(format!("{repo}/bin/release-notes")).current_dir(dir.path()).args(["build-1", "A subject", "HEAD"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "build-1\n\nA subject\nThis update may ask you: Sort the old tasks\n", "{}", String::from_utf8_lossy(&out.stderr));
}
