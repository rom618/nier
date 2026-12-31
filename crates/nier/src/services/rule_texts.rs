//! The rules shipped as text files (`mods/nier/`, `mods/dev-rules/`), built into the program, and what the person chose among them.

use serde::Deserialize;
use std::sync::LazyLock;

pub const QUESTIONS: &str = "questions";
pub const SHOW_FIRST: &str = "show-first";
pub const QUIET_LIST: &str = "quiet-list";
pub const SHARED_BUILDS: &str = "shared-builds";

/// What a rule may need from the computer.
pub const NEEDS_PICTURES: &str = "pictures";
pub const NEEDS_ROLES: &str = "roles";

#[derive(Deserialize)]
struct Manifest {
    rules: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    title: String,
    file: String,
    #[serde(default)]
    why: String,
    #[serde(default)]
    tick: bool,
    #[serde(default, rename = "for")]
    given_to: Vec<String>,
    #[serde(default)]
    depends: Vec<String>,
    needs: Option<String>,
}

pub struct Rule {
    pub id: String,
    pub title: String,
    pub text: &'static str,
    /// The one line shown beside its box.
    pub why: String,
    /// How its box starts in the list; nothing applies before the person confirms.
    pub tick: bool,
    pub subagents: bool,
    pub depends: Vec<String>,
    pub needs: Option<String>,
}

fn parse(manifest: &str, files: &[(&str, &'static str)]) -> Vec<Rule> {
    let manifest: Manifest = serde_json::from_str(manifest).expect("the rules shipped with Nier are checked by the tests");
    let rule = |e: Entry, text: &'static str| Rule { id: e.id, title: e.title, text: text.trim_end(), why: e.why, tick: e.tick, subagents: e.given_to.iter().any(|to| to == "subagents"), depends: e.depends, needs: e.needs };
    manifest.rules.into_iter().filter_map(|e| files.iter().find(|(file, _)| *file == e.file).map(|(_, text)| rule(e, text))).collect()
}

macro_rules! shipped {
    ($folder:literal, $($file:literal),*) => {
        parse(include_str!(concat!("../../../../mods/", $folder, "/nier.json")), &[$(($file, include_str!(concat!("../../../../mods/", $folder, "/", $file)))),*])
    };
}

static HABITS: LazyLock<Vec<Rule>> = LazyLock::new(|| shipped!("nier", "rules/questions.md", "rules/show-first.md", "rules/quiet-list.md", "rules/shared-builds.md"));

static CODING: LazyLock<Vec<Rule>> = LazyLock::new(|| shipped!("dev-rules", "rules/plan-first.md", "rules/own-files.md", "rules/review.md", "rules/ui-proof.md", "rules/model-roles.md", "rules/follow-plan.md", "rules/batches.md"));

pub fn habits() -> &'static [Rule] {
    &HABITS
}

/// Proposed, never imposed.
pub fn coding() -> &'static [Rule] {
    &CODING
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodingRule {
    pub title: String,
    /// The wording the person accepted.
    pub text: String,
    pub subagents: bool,
}

/// The rules of the plugged-in repository that this conversation is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct RepoChosen {
    pub name: String,
    pub title: String,
    pub company: bool,
    /// Empty when the engine already has the texts from the organisation.
    pub rules: Vec<CodingRule>,
}

/// The default is a new install: every habit of Nier on, no coding rule, no repository.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    pub off: Vec<String>,
    pub repo: Option<RepoChosen>,
    pub coding: Vec<CodingRule>,
}

impl Chosen {
    /// The text of a habit, empty when the person turned it off.
    pub fn habit(&self, id: &str) -> &'static str {
        habits().iter().find(|r| r.id == id && !self.off.iter().any(|off| off == id)).map_or("", |r| r.text)
    }

    /// Which of two rules wins, told at the top of the start message.
    pub fn order_line(&self) -> String {
        let repo = self.repo.as_ref().map_or_else(String::new, |r| match r.company {
            true => format!("your company's rules, {}; ", r.title),
            false => format!("the rules of {}; ", r.title),
        });
        format!("When two instructions disagree, the first of these wins: what the user says in this conversation; this topic's notes; how Nier's tools, folders, task list and the user's list work, which no rule changes; {repo}then the other habits and rules given here.")
    }

    /// The repository's rules then the coding rules, each empty when there is none.
    pub fn sections(&self) -> String {
        let repo = self.repo.as_ref().map_or_else(String::new, |repo| section(&format!("## Rules of {}", repo.title), &repo.rules, |r| format!("### {} (from: {})\n{}\n", r.title, repo.name, r.text)));
        repo + &section("## Coding rules the user chose", &self.coding, |r| format!("- {}: {}\n", r.title, r.text))
    }
}

/// An engine's own sub-agents do not receive Nier's text, so the main agent is asked to pass theirs on.
fn section(heading: &str, rules: &[CodingRule], line: impl Fn(&CodingRule) -> String) -> String {
    let lines = |subagents: bool| rules.iter().filter(|r| r.subagents == subagents).map(&line).collect::<String>();
    let (own, passed) = (lines(false), lines(true));
    if own.is_empty() && passed.is_empty() {
        return String::new();
    }
    let passed = if passed.is_empty() { passed } else { format!("Put these in the brief of any agent you start; they hold for you too:\n{passed}") };
    format!("{heading}\n{own}{passed}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(rules: &[Rule]) -> Vec<&str> {
        rules.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn every_listed_rule_has_its_text() {
        assert_eq!(ids(habits()), [QUESTIONS, SHOW_FIRST, QUIET_LIST, SHARED_BUILDS]);
        assert_eq!(ids(coding()), ["plan-first", "own-files", "review", "ui-proof", "model-roles", "follow-plan", "batches"]);
        assert!(habits().iter().chain(coding()).all(|r| !r.text.is_empty() && !r.title.is_empty()));
        assert!(coding().iter().all(|r| !r.why.is_empty() && r.depends.iter().all(|d| ids(coding()).contains(&d.as_str()))));
    }

    #[test]
    fn no_coding_rule_caps_the_agents_or_names_a_model_or_a_brand() {
        for r in coding() {
            let text = r.text.to_lowercase();
            for word in ["at most", "no more than", "limit", "opus", "sonnet", "haiku", "gpt", "gemini", "claude", "codex", "gitlab", "github"] {
                assert!(!text.contains(word), "{}: {word}", r.id);
            }
            assert!(!text.contains(|c: char| c.is_ascii_digit()), "{}", r.id);
        }
    }

    #[test]
    fn sub_agent_rules_are_asked_to_be_passed_on_and_nothing_is_said_without_a_rule() {
        assert_eq!(Chosen::default().sections(), "");
        let rule = |title: &str, subagents| CodingRule { title: title.into(), text: "text.".into(), subagents };
        let chosen = Chosen { coding: vec![rule("Theirs", true), rule("Mine", false)], ..Default::default() };
        assert_eq!(chosen.sections(), "## Coding rules the user chose\n- Mine: text.\nPut these in the brief of any agent you start; they hold for you too:\n- Theirs: text.\n");
    }
}
