use super::question::Question;
use crate::services::topic_ops::valid_model;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use utoipa::ToSchema;

include!(concat!(env!("OUT_DIR"), "/update_prompts.rs"));

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Front {
    pub id: String,
    pub title: String,
    pub why: String,
    pub model: String,
    pub effort: String,
    pub may_change: Vec<Kind>,
    pub never_touches: String,
    #[serde(default)]
    pub replaces: Vec<String>,
    #[serde(with = "yaml_serde::with::singleton_map")]
    pub when: Question,
    #[serde(default, with = "yaml_serde::with::singleton_map")]
    pub done: Option<Question>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Tasks,
    Goals,
    Topics,
    Threads,
    Sessions,
    Messages,
}

#[derive(Debug)]
pub struct PromptFile {
    pub name: &'static str,
    pub front: Front,
    pub body: &'static str,
}

pub fn parse(name: &'static str, text: &'static str) -> Result<PromptFile, String> {
    let (front, body) = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n")).ok_or("no front matter between two --- lines")?;
    let front: Front = yaml_serde::from_str(front).map_err(|e| e.to_string())?;
    if !named_after(name, &front.id) {
        return Err(format!("the file must be named <yyyy-mm-dd>-{}.md", front.id));
    }
    if !valid_model(&front.model) {
        return Err(format!("unknown model {}", front.model));
    }
    for question in std::iter::once(&front.when).chain(&front.done) {
        question.check()?;
    }
    Ok(PromptFile { name, front, body })
}

fn named_after(name: &str, id: &str) -> bool {
    let Some(date) = name.strip_suffix(".md").and_then(|n| n.strip_suffix(id)).and_then(|n| n.strip_suffix('-')) else { return false };
    date.len() == 10 && date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

/// The files that parse, in date order, and why each other one is left out.
pub fn load(files: &[(&'static str, &'static str)]) -> (Vec<PromptFile>, Vec<String>) {
    let mut sorted = files.to_vec();
    sorted.sort();
    let (mut out, mut errors): (Vec<PromptFile>, Vec<String>) = (Vec::new(), Vec::new());
    for (name, text) in sorted {
        match parse(name, text) {
            Ok(file) if out.iter().any(|f| f.front.id == file.front.id) => errors.push(format!("{name}: the id {} is already used", file.front.id)),
            Ok(file) => out.push(file),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (out, errors)
}

pub fn all() -> &'static [PromptFile] {
    static ALL: OnceLock<Vec<PromptFile>> = OnceLock::new();
    ALL.get_or_init(|| {
        let (files, errors) = load(FILES);
        for error in errors {
            tracing::error!(error = %error, "update prompt left out");
        }
        files
    })
}
