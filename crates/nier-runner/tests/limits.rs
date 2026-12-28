#[allow(dead_code)]
#[path = "../../nier/tests/common/scan.rs"]
mod scan;
use scan::*;

const MAX_FILE_LINES: usize = 600;
const MAX_FN_LINES: usize = 80;
const PATTERNS: &[&str] = &[".unwrap()", ".expect(", "panic!(", "unreachable!("];

#[test]
fn production_code_stays_within_the_limits() {
    let files = rust_files();
    assert!(!files.is_empty());
    let mut problems = Vec::new();
    for f in files {
        let prod = prod_part(&f.text);
        let lines = prod.lines().count();
        if lines > MAX_FILE_LINES {
            problems.push(format!("{}: {lines} lines", f.rel));
        }
        for (name, len) in fn_lengths(prod) {
            if len > MAX_FN_LINES {
                problems.push(format!("{}:{name}: {len} lines", f.rel));
            }
        }
        let masked = mask(prod);
        let unwraps: usize = PATTERNS.iter().map(|p| count_all(&masked, p)).sum();
        if unwraps > 0 {
            problems.push(format!("{}: {unwraps} unwrap, expect, panic or unreachable", f.rel));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
