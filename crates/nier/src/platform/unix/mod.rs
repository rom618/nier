pub mod files;
pub mod group;
pub mod ipc;

/// Runs a person's script and writes its exit code where Nier reads it, even once Nier has restarted.
pub(crate) const SCRIPT_WRAPPER: &str = r#"end=$1; shift; "$@"; code=$?; printf %s "$code" > "$end.tmp" && mv "$end.tmp" "$end""#;
