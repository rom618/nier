#![cfg(unix)]

mod common;

use common::{fake_program, sh_path};
use nier::engine::EngineKind;
use nier::engine::profile::probe::{self, EngineState, Found};
use nier::services::models::{self, Take};
use serde_json::json;
use std::path::Path;

const SIGNED_IN: &str = r#"{"id":2,"result":{"account":{"type":"apiKey"},"requiresOpenaiAuth":true}}"#;
const SIGNED_OUT: &str = r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}"#;
const PAGE_1: &str = r#"{"id":3,"result":{"data":[{"model":"gpt-example","displayName":"GPT Example","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}]},{"model":"gpt-unseen","displayName":"Unseen","hidden":true}],"nextCursor":"p2"}}"#;
const PAGE_2: &str = r#"{"id":4,"result":{"data":[{"model":"gpt-other","displayName":"gpt-other","hidden":false}],"nextCursor":null}}"#;

const UNRULED: &str = r#"{"id":100,"result":{"requirements":null}}"#;
const RULED: &str = r#"{"id":100,"result":{"requirements":{"allowedPermissionProfiles":{":read-only":true,":danger-full-access":true,"example-profile":true},"defaultPermissions":"example-profile"}}}"#;
const ALLOWED: &str = r#"{"id":100,"result":{"requirements":{"allowedPermissionProfiles":{"nier_sub":true,"example-profile":true}}}}"#;
const NO_SUCH_METHOD: &str = r#"{"id":100,"error":{"code":-32601,"message":"unknown method"}}"#;

fn fake_codex(dir: &Path, account: &str) -> String {
    ruled_codex(dir, account, UNRULED)
}

fn ruled_codex(dir: &Path, account: &str, requirements: &str) -> String {
    let body = format!(
        r#"[ "$1 $2 $3" = "app-server --listen stdio://" ] || exit 2
echo run >> {dir}/codex-runs
while read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{{"id":1,"result":{{}}}}' ;;
    *'"method":"account/read"'*) echo '{{"method":"remoteControl/status/changed","params":{{}}}}'; echo '{account}' ;;
    *'"method":"model/list"'*'"cursor":"p2"'*) echo '{PAGE_2}' ;;
    *'"method":"model/list"'*) echo '{PAGE_1}' ;;
    *'"method":"configRequirements/read"'*) echo '{requirements}' ;;
  esac
done"#,
        dir = sh_path(dir)
    );
    fake_program(dir, "codex", &body).display().to_string()
}

fn fake_claude(dir: &Path, logged_in: bool) -> String {
    let model = |value: &str, resolved: &str, name: &str| json!({"value": value, "resolvedModel": resolved, "displayName": name, "supportedEffortLevels": ["low", "max"]});
    let models = [
        model("default", "claude-opus-example", "Default (recommended)"),
        model("opus", "claude-opus-example", "Opus Example"),
        model("claude-haiku-example", "claude-haiku-example", "claude-haiku-example"),
        model("gpt-example", "gpt-example", "gpt-example"),
        model("neon", "claude-haiku-example", "A carried model"),
        model("claude-carrier", "gemini-example", "A claude name for another model"),
    ];
    let answer = json!({"type": "control_response", "response": {"subtype": "success", "request_id": "1", "response": {"models": models}}});
    let body = format!(
        r#"if [ "$1" = auth ]; then echo '{{"loggedIn": {logged_in}}}'; exit 0; fi
read -r line
case "$line" in *'"subtype":"initialize"'*) ;; *) exit 2 ;; esac
echo '{{"type":"system","subtype":"hook_started"}}'
cat <<'EOF'
{answer}
EOF
cat >/dev/null"#
    );
    fake_program(dir, "claude", &body).display().to_string()
}

fn found(id: &str, label: &str, efforts: &[&str]) -> Found {
    Found { id: id.into(), label: label.into(), efforts: efforts.iter().map(|e| e.to_string()).collect() }
}

fn runs(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("codex-runs")).unwrap_or_default().lines().count()
}

fn ids(list: &[models::ModelChoice]) -> Vec<(&str, &str)> {
    list.iter().map(|m| (m.id.as_str(), m.group.as_str())).collect()
}

const PI_ONE: &str = r#"{"id":"1","type":"response","command":"get_available_models","success":true,"data":{"models":[{"id":"model-a","name":"Model A","provider":"example"}]}}"#;
const PI_NONE: &str = r#"{"id":"1","type":"response","command":"get_available_models","success":true,"data":{"models":[]}}"#;

fn fake_pi(dir: &Path, answer: &str) -> String {
    let body = format!(
        r#"[ "$1 $2 $3" = "--mode rpc --no-session" ] || exit 2
read -r line
case "$line" in *'"type":"get_available_models"'*) ;; *) exit 2 ;; esac
echo '{{"type":"extension_ui_request","id":"9"}}'
echo '{answer}'
cat >/dev/null"#
    );
    fake_program(dir, "pi", &body).display().to_string()
}

#[tokio::test]
async fn agy_lists_its_models_or_says_to_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let listing = fake_program(dir.path(), "listing", r#"[ "$1" = models ] || exit 2
printf 'gemini-example-high\tGemini Example (High)\n'"#).display().to_string();
    assert_eq!(probe::agy(&listing).await.unwrap(), (EngineState::Ready, vec![found("gemini-example", "Gemini Example", &[])], false));
    let out = fake_program(dir.path(), "out", "echo 'Error: Please Sign in to continue' >&2\nexit 1").display().to_string();
    assert_eq!(probe::agy(&out).await.unwrap(), (EngineState::SignedOut { how: "agy".into() }, vec![], false));
    let broken = fake_program(dir.path(), "broken", "echo first\necho 'no network' >&2\nexit 1").display().to_string();
    assert!(probe::agy(&broken).await.unwrap_err().ends_with("no network"));
    let missing = dir.path().join("none").display().to_string();
    assert_eq!(probe::agy(&missing).await.unwrap(), (EngineState::NotInstalled, vec![], false));
}

#[tokio::test]
async fn pi_lists_its_models_and_none_means_signed_out() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(probe::pi(&fake_pi(dir.path(), PI_ONE)).await.unwrap(), (EngineState::Ready, vec![found("example/model-a", "Model A", &[])], false));
    assert_eq!(probe::pi(&fake_pi(dir.path(), PI_NONE)).await.unwrap(), (EngineState::SignedOut { how: "pi, then /login".into() }, vec![], false));
    let missing = dir.path().join("none").display().to_string();
    assert_eq!(probe::pi(&missing).await.unwrap(), (EngineState::NotInstalled, vec![], false));
}

#[tokio::test]
async fn codex_lists_every_page_without_the_hidden_models() {
    let dir = tempfile::tempdir().unwrap();
    let (state, list, _) = probe::codex(&fake_codex(dir.path(), SIGNED_IN)).await.unwrap();
    assert_eq!(state, EngineState::Ready);
    assert_eq!(list, [found("gpt-example", "GPT Example", &["low", "high"]), found("gpt-other", "gpt-other", &[])]);
}

#[tokio::test]
async fn a_signed_out_codex_says_how_to_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let answer = probe::codex(&fake_codex(dir.path(), SIGNED_OUT)).await.unwrap();
    assert_eq!(answer, (EngineState::SignedOut { how: "codex login".into() }, vec![], false));
}

#[tokio::test]
async fn codex_says_when_its_requirements_replace_a_profile_of_niers() {
    for (requirements, full_only) in [(UNRULED, false), (RULED, true), (ALLOWED, false), (NO_SUCH_METHOD, false)] {
        let dir = tempfile::tempdir().unwrap();
        let (state, _, answered) = probe::codex(&ruled_codex(dir.path(), SIGNED_IN, requirements)).await.unwrap();
        assert_eq!((state, answered), (EngineState::Ready, full_only), "{requirements}");
    }
}

#[tokio::test]
async fn a_missing_program_is_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("none").display().to_string();
    assert_eq!(probe::codex(&missing).await.unwrap(), (EngineState::NotInstalled, vec![], false));
    assert_eq!(probe::claude(&missing).await.unwrap(), (EngineState::NotInstalled, vec![], false));
}

#[tokio::test]
async fn a_program_that_stops_without_answering_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let silent = fake_program(dir.path(), "silent", "exit 0").display().to_string();
    assert!(probe::codex(&silent).await.is_err());
    assert!(probe::claude(&silent).await.is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_probe_out_of_time_leaves_no_process() {
    let dir = tempfile::tempdir().unwrap();
    let body = format!("echo $$ > {}/pid\nexec sleep 120", sh_path(dir.path()));
    let slow = fake_program(dir.path(), "slow", &body).display().to_string();
    let error = probe::codex_within(&slow, std::time::Duration::from_secs(20)).await.unwrap_err();
    assert!(error.contains("over 20 s"), "{error}");
    let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
    assert!(!Path::new("/proc").join(pid.trim()).exists(), "{pid}");
}

#[tokio::test]
async fn claude_keeps_its_own_family_and_drops_default() {
    let dir = tempfile::tempdir().unwrap();
    let (state, list, _) = probe::claude(&fake_claude(dir.path(), true)).await.unwrap();
    assert_eq!(state, EngineState::Ready);
    assert_eq!(list, [found("opus", "Opus Example", &["low", "max"]), found("claude-haiku-example", "claude-haiku-example", &["low", "max"])]);
    let (state, ..) = probe::claude(&fake_claude(dir.path(), false)).await.unwrap();
    assert_eq!(state, EngineState::SignedOut { how: "claude auth login".into() });
}

#[tokio::test]
async fn without_the_command_the_menu_lists_what_the_engines_say() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, claude) = (fake_codex(dir.path(), SIGNED_IN), fake_claude(dir.path(), true));
    let pi = fake_pi(dir.path(), PI_ONE);
    let env = common::env_with(|c| {
        c.pi_bin = pi;
        c.models_command = None;
        c.codex_bin = codex;
        c.claude_bin = claude;
    })
    .await;
    let (_, v) = env.call("GET", "/api/engines", None).await;
    let listed = |i: usize| v[i]["models"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(listed(0), ["opus", "claude-haiku-example"]);
    assert_eq!(listed(2), ["gpt-example", "gpt-other"]);
    assert_eq!(listed(1), ["example/model-a"], "without the command pi is asked itself");
    assert_eq!(ids(&models::list(&env.state, "codex", Take::Cached).await.unwrap()), [("gpt-example", "main"), ("gpt-other", "older")]);
    assert_eq!(models::state(&env.state, EngineKind::Codex, Take::Cached).await, EngineState::Ready);
    assert_eq!(runs(dir.path()), 1, "a good answer is kept");
    models::list(&env.state, "codex", Take::Refresh).await.unwrap();
    assert_eq!(runs(dir.path()), 2);
    assert_eq!(models::state(&env.state, EngineKind::Pi, Take::Cached).await, EngineState::Ready);
}

#[tokio::test]
async fn a_signed_out_or_missing_engine_is_an_error_and_claude_keeps_its_fixed_list() {
    let dir = tempfile::tempdir().unwrap();
    let codex = fake_codex(dir.path(), SIGNED_OUT);
    let missing = dir.path().join("none").display().to_string();
    let env = common::env_with(|c| {
        c.models_command = None;
        c.codex_bin = codex;
        c.claude_bin = missing;
    })
    .await;
    let error = models::list(&env.state, "codex", Take::Cached).await.unwrap_err();
    assert_eq!(error, "Codex is signed out. The person must sign in: `codex login`.");
    models::list(&env.state, "codex", Take::Cached).await.unwrap_err();
    assert_eq!(runs(dir.path()), 1, "an error is kept for a while");
    let slot = env.state.models.lock().await.get("codex probe").unwrap().clone();
    slot.lock().await.as_mut().unwrap().0 -= std::time::Duration::from_secs(301);
    models::list(&env.state, "codex", Take::Cached).await.unwrap_err();
    assert_eq!(runs(dir.path()), 2);
    assert_eq!(models::list(&env.state, "claude-code", Take::Cached).await.unwrap(), models::claude_models());
    assert_eq!(models::state(&env.state, EngineKind::ClaudeCode, Take::Cached).await, EngineState::NotInstalled);
}

#[tokio::test]
async fn the_command_still_wins_when_set() {
    let dir = tempfile::tempdir().unwrap();
    let list = r#"[{"tool":"codex","models":[{"model":"gpt-listed","label":"gpt-listed"}]}]"#;
    let command = fake_program(dir.path(), "models", &format!("echo '{list}'")).display().to_string();
    let codex = fake_codex(dir.path(), SIGNED_IN);
    let env = common::env_with(|c| {
        c.models_command = Some(vec![command]);
        c.codex_bin = codex;
        c.claude_bin = "false".into();
    })
    .await;
    assert_eq!(ids(&models::list(&env.state, "codex", Take::Cached).await.unwrap()), [("gpt-listed", "older")]);
    assert_eq!(models::list(&env.state, "claude-code", Take::Cached).await.unwrap(), models::claude_models());
    assert_eq!(runs(dir.path()), 0);
}
