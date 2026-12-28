mod common;
use common::scan::router_routes;

#[test]
fn every_router_route_is_in_api_yaml() {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut routes = router_routes(&std::fs::read_to_string(format!("{root}/src/lib.rs")).unwrap());
    routes.extend(router_routes(&std::fs::read_to_string(format!("{root}/src/http/agent/mod.rs")).unwrap()));
    assert!(routes.len() > 80, "route parsing found only {}", routes.len());
    let yaml: yaml_serde::Value = yaml_serde::from_str(&std::fs::read_to_string(format!("{root}/../../api.yaml")).unwrap()).unwrap();
    let mut documented = std::collections::BTreeSet::new();
    for (path, item) in yaml["paths"].as_mapping().unwrap() {
        for (method, _) in item.as_mapping().unwrap() {
            documented.insert((method.as_str().unwrap().to_string(), path.as_str().unwrap().to_string()));
        }
    }
    let missing: Vec<_> = routes.difference(&documented).collect();
    let extra: Vec<_> = documented.difference(&routes).collect();
    assert!(missing.is_empty(), "routes missing from api.yaml: {missing:?}");
    assert!(extra.is_empty(), "api.yaml paths with no route: {extra:?}");
}
