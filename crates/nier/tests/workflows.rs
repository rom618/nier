#[test]
fn the_mac_workflow_runs_by_hand_only() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/workflows/macos.yml");
    let yaml: yaml_serde::Value = yaml_serde::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let triggers: Vec<_> = yaml["on"].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap()).collect();
    assert_eq!(triggers, ["workflow_dispatch"]);
}
