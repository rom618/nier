#[test]
fn the_mac_workflow_runs_by_hand_or_on_a_next_mac_branch() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/workflows/macos.yml");
    let yaml: yaml_serde::Value = yaml_serde::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let triggers: Vec<_> = yaml["on"].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap()).collect();
    assert_eq!(triggers, ["workflow_dispatch", "push"]);
    assert_eq!(yaml["on"]["push"]["branches"], yaml_serde::from_str::<yaml_serde::Value>("['next/mac**']").unwrap());
}
