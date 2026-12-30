use nier::config::Config;

// Alone in its binary: removing a variable is only safe while nothing else reads the environment.
#[test]
fn nothing_outside_nier_is_named_without_a_setting() {
    for name in ["NIER_MODELS_COMMAND", "NIER_READER_REPOS", "NIER_WORKER_DISABLED_PLUGINS"] {
        unsafe { std::env::remove_var(name) };
    }
    let dir = tempfile::tempdir().unwrap();
    let written = dir.path().join("link/topics");
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
    unsafe { std::env::set_var("NIER_TOPICS", &written) };
    let config = Config::from_env();
    assert_eq!(config.topics_dir, written);
    assert!(config.models_command.is_none());
    assert!(config.reader_repos.is_empty());
    assert!(config.worker_disabled_plugins.is_empty());
}
