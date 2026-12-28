use nier::services::auto_items::{Found, MODEL, read};
use nier::util::lang::{self, Lang};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

fn ask(model: &str, prompt: &str) -> String {
    let dir = std::env::temp_dir();
    let mut child = Command::new("claude")
        .args(["-p", "--model", model, "--tools", "", "--no-session-persistence", "--setting-sources", ""])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(prompt.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "claude failed");
    String::from_utf8(out.stdout).unwrap()
}

fn in_another_language(f: &Found, reply: Lang) -> bool {
    let choices = f.choices.join(" ");
    [f.text.clone(), choices.clone(), format!("{} {choices}", f.text)].iter().any(|t| lang::of(t).is_some_and(|l| l != reply))
}

fn words<'a>(case: &'a Value, key: &str) -> Vec<&'a str> {
    case[key].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

/// What a case asks of the form itself: its language, the choices offered, and a text that names what is decided.
fn form_faults(case: &Value, found: &[Found]) -> Vec<String> {
    let Some(f) = found.first() else { return vec!["no question".into()] };
    let (text, choices) = (f.text.to_lowercase(), f.choices.iter().map(|c| c.to_lowercase()).collect::<Vec<_>>());
    let mut faults = Vec::new();
    let language = if case["lang"] == "en" { Lang::English } else { Lang::French };
    if found.iter().any(|f| in_another_language(f, language)) {
        faults.push("language".into());
    }
    if (choices.len() as u64) < case["min_choices"].as_u64().unwrap_or(0) {
        faults.push(format!("{} choices", choices.len()));
    }
    if case["first"].as_str().is_some_and(|w| !choices.first().is_some_and(|c| c.contains(w))) {
        faults.push("recommended not first".into());
    }
    for w in words(case, "choices_mention") {
        if !choices.iter().any(|c| c.contains(w)) {
            faults.push(format!("no choice says {w}"));
        }
    }
    let about = words(case, "about");
    if !about.is_empty() && !about.iter().any(|w| text.contains(w)) {
        faults.push("the text does not say what it is about".into());
    }
    faults
}

#[tokio::test]
#[ignore = "calls the real model; set NIER_AUTO_ITEMS_CASES to a directory holding cases.json"]
async fn the_classifier_on_real_replies() {
    let dir = std::env::var("NIER_AUTO_ITEMS_CASES").unwrap();
    let model = std::env::var("NIER_AUTO_ITEMS_MODEL").unwrap_or_else(|_| MODEL.to_string());
    let runs: usize = std::env::var("NIER_AUTO_ITEMS_RUNS").map(|v| v.parse().unwrap()).unwrap_or(1);
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/cases.json")).unwrap()).unwrap();
    let mut tp: BTreeMap<&str, u32> = BTreeMap::new();
    let mut fp: BTreeMap<&str, u32> = BTreeMap::new();
    let mut fneg: BTreeMap<&str, u32> = BTreeMap::new();
    let mut expected: BTreeMap<&str, u32> = BTreeMap::new();
    let mut unusable = 0;
    let (mut answered, mut asked_again) = (0, 0);
    let (mut forms, mut good_forms, mut foreign) = (0, 0, 0);
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let reply = case["reply"].as_str().unwrap();
        let want = case["expect"].as_str().filter(|w| *w == "question");
        let open: Vec<(i64, String, String)> =
            case["open"].as_array().unwrap().iter().map(|o| (o["id"].as_i64().unwrap(), o["kind"].as_str().unwrap().to_string(), o["text"].as_str().unwrap().to_string())).collect();
        for run in 1..=runs {
            let mut calls = 0;
            let asking = |question: String| {
                calls += 1;
                std::future::ready(Ok(ask(&model, &question)))
            };
            let read = read(1, reply, &open, case["topic"].as_str().unwrap(), asking).await;
            answered += 1;
            if calls > 1 {
                asked_again += 1;
                println!("{name} run {run}: asked twice");
            }
            let found = match read {
                Ok(f) => f,
                Err(e) => {
                    unusable += 1;
                    println!("{name} run {run}: UNUSABLE {e}");
                    continue;
                }
            };
            for f in &found {
                let other = lang::of(reply).is_some_and(|l| in_another_language(f, l));
                foreign += u32::from(other);
                println!("{name} run {run}: item{} {:?} {:?}", if other { " (other language)" } else { "" }, f.text, f.choices);
            }
            if case["lang"].is_string() {
                let faults = form_faults(case, &found);
                forms += 1;
                good_forms += u32::from(faults.is_empty());
                println!("{name} run {run}: form {}", if faults.is_empty() { "PASS".into() } else { format!("FAIL {faults:?}") });
            }
            let got: Vec<&str> = found.iter().map(|_| "question").collect();
            let allowed = case["count"].as_u64().unwrap_or(1);
            let mut right = 0;
            for k in &got {
                if Some(*k) == want && right < allowed {
                    right += 1;
                    *tp.entry(k).or_default() += 1;
                } else {
                    *fp.entry(k).or_default() += 1;
                }
            }
            if let Some(w) = want {
                *expected.entry(w).or_default() += 1;
                if right == 0 {
                    *fneg.entry(w).or_default() += 1;
                }
            }
            println!("{name} run {run}: expected {want:?} got {got:?} {}", if got.is_empty() && want.is_none() || right as usize == got.len() && right > 0 { "PASS" } else { "FAIL" });
        }
    }
    println!("model {model}, {} cases x {runs} runs, {unusable} unusable answers", cases.len());
    println!("asked twice: {asked_again} of {answered} replies");
    println!("forms: {good_forms} of {forms} as expected; items in another language than the reply: {foreign}");
    for k in ["question"] {
        let (t, f) = (tp.get(k).copied().unwrap_or(0), fp.get(k).copied().unwrap_or(0));
        let (e, m) = (expected.get(k).copied().unwrap_or(0), fneg.get(k).copied().unwrap_or(0));
        let precision = if t + f > 0 { format!("{:.0}%", 100.0 * t as f64 / (t + f) as f64) } else { "n/a".into() };
        let recall = if e > 0 { format!("{:.0}%", 100.0 * (e - m) as f64 / e as f64) } else { "n/a".into() };
        println!("{k}: precision {precision} ({t} right, {f} wrong), recall {recall} ({} of {e})", e - m);
    }
}
