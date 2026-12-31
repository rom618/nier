use axum::http::StatusCode;
use crate::util::said::said;
use crate::util::{lang, lang::Lang, text::render};
use crate::AppState;
use crate::db::items::{self as items_q, ItemRow, NewItem};
use crate::db::{events as events_q, now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{self, normalized_text};
use crate::services::pending::Choice;
use crate::services::sure_questions;
use crate::services::topics::TopicKind;
use serde::Deserialize;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const MODEL: &str = "haiku";
pub use crate::services::workers::AUTO_ITEM_PREFIX as PREFIX;
pub const ORIGIN: &str = "auto";
pub const WAIT: Duration = Duration::from_secs(20);
pub const MAX_ITEMS: usize = 3;
pub const MAX_QUESTIONS: usize = 6;
const REPLY_CHARS: usize = 4000;
const MAX_CHOICES: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub text: String,
    pub quote: String,
    pub choices: Vec<String>,
}

pub use crate::services::model::turn::{TurnReply, asks_person};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    kind: String,
    text: String,
    quote: String,
    #[serde(default)]
    choices: Vec<String>,
    #[serde(default)]
    answer: Option<String>,
}

fn answer_fits(answer: Option<&str>, choices: usize) -> bool {
    match answer {
        Some("yes_no") => choices == 2,
        Some("options") => (2..=MAX_CHOICES).contains(&choices),
        Some("open") => choices == 0,
        _ => false,
    }
}

const REQUEST_MARKERS: [&str; 27] = [
    "?",
    "dis-moi",
    "dis moi",
    "tu veux",
    "veux-tu",
    "veux tu",
    "peux-tu",
    "peux tu",
    "est-ce que tu",
    "ton accord",
    "ton avis",
    "confirme",
    "choisis",
    "préfères",
    "tes réponses",
    "ta réponse",
    "your answers",
    "tell me",
    "do you want",
    "would you like",
    "should i",
    "shall i",
    "let me know",
    "your call",
    "your approval",
    "your answer",
    "please confirm",
];

fn has_marker(text: &str) -> bool {
    let text = text.to_lowercase().replace("sans ton accord", "").replace("avant ton accord", "");
    REQUEST_MARKERS.iter().any(|m| text.contains(m))
}

const NOTIFY_WHEN: [&str; 14] = [
    "dis-moi quand",
    "dis moi quand",
    "dis-moi dès que",
    "dis-moi une fois",
    "préviens-moi quand",
    "préviens moi quand",
    "préviens-moi dès que",
    "prévenez-moi quand",
    "let me know when",
    "let me know once",
    "let me know as soon as",
    "tell me when",
    "tell me once",
    "tell me as soon as",
];

fn is_notify_when(quote: &str) -> bool {
    let quote = quote.to_lowercase();
    NOTIFY_WHEN.iter().any(|m| quote.contains(m))
}

fn addresses_person(quote: &str, reply: &str) -> bool {
    if has_marker(quote) {
        return true;
    }
    let (lower_reply, lower_quote) = (reply.to_lowercase(), quote.trim().to_lowercase());
    let Some(at) = lower_reply.find(&lower_quote) else { return false };
    let line_start = lower_reply[..at].rfind('\n').map_or(0, |i| i + 1);
    let item = lower_reply[line_start..].trim_start();
    let in_list = item.starts_with(|c: char| c.is_ascii_digit()) || item.starts_with("- ") || item.starts_with("* ");
    let para_start = lower_reply[..at].rfind("\n\n").map_or(0, |i| i + 2);
    in_list && has_marker(&lower_reply[para_start..at])
}

fn whole_text(text: &str) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The language of the reply's prose, its code blocks left out.
fn language_of(reply: &str) -> Option<Lang> {
    lang::of(&reply.split("```").step_by(2).collect::<Vec<_>>().join(" "))
}

fn in_another(text: &str, language: Option<Lang>) -> bool {
    matches!((lang::of(text), language), (Some(a), Some(b)) if a != b)
}

fn yes_no_like(label: String, language: Option<Lang>) -> String {
    match (language, label.to_lowercase().as_str()) {
        (Some(Lang::English), "oui") => "Yes".into(),
        (Some(Lang::English), "non") => "No".into(),
        (Some(Lang::French), "yes") => "Oui".into(),
        (Some(Lang::French), "no") => "Non".into(),
        _ => label,
    }
}

fn yes_or_no(choices: &[String], language: Lang) -> bool {
    let words = match language {
        Lang::French => ["oui", "non"],
        Lang::English => ["yes", "no"],
    };
    choices.len() == 2 && choices.iter().all(|c| words.contains(&c.split(|x: char| !x.is_alphabetic()).next().unwrap_or("").to_lowercase().as_str()))
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

fn folded(text: &str) -> String {
    normalized_text(&text.replace(['*', '`'], ""))
}

const TEMPLATE: &str = include_str!("../../prompts/auto_items.txt");

fn example_questions() -> &'static [String] {
    static EXAMPLES: OnceLock<Vec<String>> = OnceLock::new();
    EXAMPLES.get_or_init(|| {
        let mut found = Vec::new();
        let mut rest = TEMPLATE;
        while let Some(open) = rest.find('"') {
            let Some(len) = rest[open + 1..].find('"') else { break };
            let span = &rest[open + 1..open + 1 + len];
            if span.ends_with('?') {
                found.push(normalized_text(span));
            }
            rest = &rest[open + len + 2..];
        }
        found
    })
}

pub fn prompt(reply: &str, open: &[(i64, String, String)], topic: &str) -> String {
    let language = language_of(reply);
    let reply: String = reply.trim().chars().take(REPLY_CHARS).collect();
    let mut list = String::new();
    for (id, kind, text) in open {
        list.push_str(&format!("- #{id} [{kind}] {text}\n"));
    }
    if list.is_empty() {
        list.push_str("(none)\n");
    }
    let mut prompt = render(TEMPLATE, &[("topic", topic), ("max_choices", &MAX_CHOICES.to_string()), ("max_questions", &MAX_QUESTIONS.to_string()), ("max_items", &MAX_ITEMS.to_string()), ("reply", &reply), ("list", &list)]);
    if let Some(language) = language {
        prompt.push_str(&format!("\nWrite every text and every choice in {}, the language of the reply.", language.name()));
    }
    prompt
}

/// The kinds the classifier may name besides a question. They are never items: what a reply tells the person to do stays in the reply.
const NEVER_ITEMS: [&str; 2] = ["todo", "check"];

/// Checks the classifier's answer: a malformed answer is an error; an item whose quote is not in the reply is dropped; at most `MAX_QUESTIONS`.
pub fn validate(thread_id: i64, answer: &str, reply: &str) -> Result<Vec<Found>, String> {
    read_answer(thread_id, answer, reply).map(|(found, _)| found)
}

/// `validate`, and whether a question came back in another language than the reply.
fn read_answer(thread_id: i64, answer: &str, reply: &str) -> Result<(Vec<Found>, bool), String> {
    let spoken = language_of(reply);
    let mut foreign = false;
    let (start, end) = (answer.find('{').ok_or("no JSON object")?, answer.rfind('}').ok_or("no JSON object")?);
    let a: Answer = serde_json::from_str(answer.get(start..=end).ok_or("no JSON object")?).map_err(|e| e.to_string())?;
    let raw_reply = reply;
    let reply = folded(reply);
    let mut out: Vec<Found> = Vec::new();
    for raw in a.items {
        if NEVER_ITEMS.contains(&raw.kind.trim()) {
            continue;
        }
        if raw.kind.trim() != "question" {
            return Err(format!("unknown kind {:?}", raw.kind));
        }
        let text = whole_text(&raw.text);
        if text.is_empty() {
            return Err("empty text".into());
        }
        let quote = raw.quote.trim().to_string();
        if quote.is_empty() || !reply.contains(&folded(&quote)) {
            continue;
        }
        if is_notify_when(&quote) {
            continue;
        }
        let language = spoken.or_else(|| lang::of(&quote));
        let mut choices: Vec<String> = Vec::new();
        for c in raw.choices.iter().map(|c| yes_no_like(first_line(c), language)).filter(|c| !c.is_empty()) {
            if !choices.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                choices.push(c);
            }
        }
        if !addresses_person(&quote, raw_reply) {
            tracing::debug!(thread_id, kind = %raw.kind, quote = %quote, "item dropped: its quote asks nothing of the person");
            continue;
        }
        if example_questions().contains(&normalized_text(&text)) && !reply.contains(&normalized_text(&text)) {
            tracing::debug!(thread_id, kind = %raw.kind, "item dropped: its text is an example from the prompt");
            continue;
        }
        if !answer_fits(raw.answer.as_deref(), choices.len()) {
            tracing::warn!(thread_id, kind = %raw.kind, answer = ?raw.answer, choices = choices.len(), "question kept as open: its answer type and its choices do not fit");
            choices.clear();
        }
        let wrong_text = in_another(&text, language);
        let joined = choices.join(" ");
        if let Some(spoken) = spoken
            && (wrong_text || (!choices.is_empty() && (in_another(&joined, Some(spoken)) || in_another(&format!("{text} {joined}"), Some(spoken)))))
        {
            foreign = true;
            if !yes_or_no(&choices, spoken) {
                choices.clear();
            }
        }
        let text = if wrong_text { whole_text(&quote.replace(['*', '`'], "")) } else { text };
        if out.iter().any(|f| normalized_text(&f.text) == normalized_text(&text) || folded(&f.quote) == folded(&quote)) {
            continue;
        }
        out.push(Found { text, quote, choices });
    }
    out.truncate(MAX_QUESTIONS);
    Ok((out, foreign))
}

/// Asks the classifier about a reply, and once more when a question came back in another language than the reply.
pub async fn read<F: Future<Output = ServiceResult<String>>>(thread_id: i64, reply: &str, open: &[(i64, String, String)], topic: &str, mut ask: impl FnMut(String) -> F) -> ServiceResult<Vec<Found>> {
    let unusable = |e: String| ServiceError::Internal(format!("the classifier's answer was not usable: {e}"));
    let question = prompt(reply, open, topic);
    let (first, foreign) = read_answer(thread_id, &ask(question.clone()).await?, reply).map_err(unusable)?;
    let Some(language) = language_of(reply).filter(|_| foreign) else { return Ok(first) };
    let name = language.name();
    tracing::info!(thread_id, "a question came back in another language than the reply: asking once more");
    let again = format!("{question}\nYour last answer was not written in {name}. Answer again with every text and every choice in {name}; only the quote stays an exact copy.");
    let second = match ask(again).await {
        Ok(answer) => read_answer(thread_id, &answer, reply).map_err(unusable),
        Err(e) => Err(e),
    };
    Ok(match second {
        Ok((found, _)) if found.is_empty() => {
            tracing::info!(thread_id, "the second answer has no question: the first one is kept, in the reply's own words");
            first
        }
        Ok((found, false)) => {
            tracing::info!(thread_id, "the second answer is in the reply's language");
            found
        }
        Ok((found, true)) => {
            tracing::info!(thread_id, "the second answer is in another language too: the reply's own words are shown, with no choices but Yes or No");
            found
        }
        Err(e) => {
            tracing::warn!(thread_id, error = %e, "no usable second answer: the first one is kept, in the reply's own words");
            first
        }
    })
}

/// An open item of the thread already covers it: same text, or made from the same sentence.
pub fn already_open(f: &Found, open: &[ItemRow]) -> bool {
    let (text, quote) = (normalized_text(&f.text), folded(&f.quote));
    open.iter().any(|r| normalized_text(&r.text) == text || r.body.as_deref().is_some_and(|b| folded(b) == quote))
}

fn choices_json(choices: &[String]) -> Option<String> {
    let choices: Vec<Choice> = choices.iter().map(|c| Choice { id: c.clone(), label: c.clone(), said: None }).collect();
    (!choices.is_empty()).then(|| serde_json::to_string(&choices).unwrap_or_default())
}

fn yes_no(choices: &[String]) -> bool {
    let starts = |words: [&str; 2]| choices.iter().any(|c| words.iter().any(|w| c.to_lowercase().starts_with(w)));
    choices.len() == 2 && starts(["oui", "yes"]) && starts(["non", "no"])
}

/// The sure questions of `reply`, unless a question of the thread is already open: only the model tells a repeated one.
fn sure_of(reply: &str, thread_id: i64, open: &[ItemRow]) -> Vec<Found> {
    if open.iter().any(|r| r.thread_id == Some(thread_id) && r.kind == "question") {
        return Vec::new();
    }
    let read: String = reply.trim().chars().take(REPLY_CHARS).collect();
    let mut found: Vec<Found> = sure_questions::of(&read)
        .into_iter()
        .map(|s| Found { text: s.text, quote: s.quote, choices: if s.lang == lang::Lang::French { ["Oui", "Non"] } else { ["Yes", "No"] }.map(String::from).to_vec() })
        .collect();
    found.truncate(MAX_QUESTIONS);
    found
}

fn same_sentence(row: &ItemRow, f: &Found) -> bool {
    let (shown, quote) = (folded(row.body.as_deref().unwrap_or("")), folded(&f.quote));
    !shown.is_empty() && (quote.contains(&shown) || shown.contains(&quote))
}

/// The model's reading of a question already shown. Its yes/no buttons stay as they are: the person may be about to press one.
async fn correct(state: &AppState, row: &ItemRow, f: &Found) -> ServiceResult<()> {
    let choices = if yes_no(&f.choices) { row.choices_json.clone() } else { choices_json(&f.choices) };
    if row.state != "open" || (row.text == f.text && row.choices_json == choices) {
        return Ok(());
    }
    if items_q::set_question(&state.pool, row.id, &f.text, &items::short_of(&f.text), choices.as_deref(), now_ms()).await? {
        republish(state, row.id).await?;
    }
    Ok(())
}

fn other_words(row: &ItemRow, f: &Found) -> bool {
    [Some(row.text.as_str()), row.body.as_deref()].into_iter().flatten().any(|shown| [&f.text, &f.quote].into_iter().any(|read| sure_questions::same_question(shown, read)))
}

fn answers(answered: &[ItemRow], f: &Found) -> bool {
    already_open(f, answered) || answered.iter().any(|row| same_sentence(row, f) || other_words(row, f))
}

async fn withdraw(state: &AppState, row: &ItemRow) -> ServiceResult<()> {
    if row.state == "open" && items_q::dismiss(&state.pool, row.id, items_q::By::Nier, now_ms()).await? {
        tracing::info!(thread_id = row.thread_id, item = row.id, "question shown at once withdrawn: it repeats an open item");
        republish(state, row.id).await?;
    }
    Ok(())
}

async fn republish(state: &AppState, id: i64) -> ServiceResult<()> {
    if let Some(row) = items_q::get(&state.pool, id).await? {
        items::publish(state, row).await?;
    }
    Ok(())
}

pub async fn run(state: &AppState, thread_id: i64, reply: &str, event_id: i64, turn_started: i64) -> ServiceResult<Vec<i64>> {
    let Some(thread) = topics_q::get_thread(&state.pool, thread_id).await? else { return Ok(Vec::new()) };
    let Some(topic) = topics_q::get_topic(&state.pool, thread.topic_id).await? else { return Ok(Vec::new()) };
    if topic.kind == TopicKind::Chat.as_str() || crate::services::run_topic::is_run_topic(state, topic.id).await || !items_q::auto_items_on(&state.pool, topic.id).await? {
        return Ok(Vec::new());
    }
    if !items_q::made_for_person_since(&state.pool, topic.id, thread_id, turn_started).await?.is_empty() {
        return Ok(Vec::new());
    }
    let mut open = items_q::open_of_topic_for_person(&state.pool, topic.id).await?;
    open.retain(|r| r.event_id != Some(event_id));
    let home = Home { topic_id: topic.id, thread_id, event_id };
    let answered = items_q::answered_since(&state.pool, thread_id, turn_started).await?;
    if items_q::auto_of_event(&state.pool, event_id).await?.is_empty() {
        let mut sure = sure_of(reply, thread_id, &open);
        sure.retain(|f| !answers(&answered, f));
        let shown = make(state, &home, sure, &open).await?;
        if !shown.is_empty() {
            tracing::info!(thread_id, shown = shown.len(), "questions of the reply shown before the model read it");
        }
    }
    let mut listed: Vec<(i64, String, String)> = open.iter().map(|r| (r.id, r.kind.clone(), r.text.clone())).collect();
    listed.extend(answered.into_iter().map(|r| (r.id, "question, just answered".into(), r.text)));
    let started = Instant::now();
    let found = read(thread_id, reply, &listed, &topic.name, |question| async move {
        crate::services::side::throwaway(state, format!("{PREFIX}{thread_id}-{}", now_ms()), MODEL, &crate::engine::from_app(&question), WAIT).await
    })
    .await?;
    tracing::info!(thread_id, ms = started.elapsed().as_millis() as u64, found = found.len(), "reply classified for items");
    if events_q::last_text_kind(&state.pool, thread_id).await?.as_deref() == Some("user_text") {
        return Ok(Vec::new());
    }
    let mut shown = items_q::auto_of_event(&state.pool, event_id).await?;
    let asked_otherwise = !items_q::made_for_person_since(&state.pool, topic.id, thread_id, turn_started).await?.is_empty();
    let mut open = items_q::open_of_topic_for_person(&state.pool, topic.id).await?;
    open.retain(|r| r.event_id != Some(event_id));
    if asked_otherwise {
        return Ok(Vec::new());
    }
    let mut fresh = found;
    for same in [same_sentence, other_words] {
        for f in std::mem::take(&mut fresh) {
            match shown.iter().position(|row| same(row, &f)) {
                Some(at) if already_open(&f, &open) => withdraw(state, &shown.remove(at)).await?,
                Some(at) => correct(state, &shown.remove(at), &f).await?,
                None => fresh.push(f),
            }
        }
    }
    let answered = items_q::answered_since(&state.pool, thread_id, turn_started).await?;
    fresh.retain(|f| !answers(&answered, f));
    make(state, &home, fresh, &open).await
}

struct Home {
    topic_id: i64,
    thread_id: i64,
    event_id: i64,
}

async fn make(state: &AppState, home: &Home, found: Vec<Found>, open: &[ItemRow]) -> ServiceResult<Vec<i64>> {
    let mut made = Vec::new();
    for f in found {
        if already_open(&f, open) {
            continue;
        }
        let n = NewItem {
            kind: "question".into(),
            short: items::short_of(&f.text),
            text: f.text.clone(),
            topic_id: Some(home.topic_id),
            thread_id: Some(home.thread_id),
            blocking: true,
            choices_json: choices_json(&f.choices),
            allow_other: true,
            body: Some(f.quote.clone()),
            origin: Some(ORIGIN.into()),
            event_id: Some(home.event_id),
            owner: crate::db::items::Owner::Person,
            ..Default::default()
        };
        if items::find_open_same(state, &n, "").await?.is_some() {
            continue;
        }
        made.push(items::create(state, n).await?.id);
    }
    Ok(made)
}

pub async fn set(state: &AppState, thread_id: i64, arg: &str) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(crate::error::ServiceError::NotFound)?;
    match arg.trim() {
        "on" => items_q::set_auto_items(&state.pool, thread.topic_id, true).await?,
        "off" => items_q::set_auto_items(&state.pool, thread.topic_id, false).await?,
        "" => {}
        other => return Err(crate::error::ServiceError::Told(StatusCode::BAD_REQUEST, said!("/auto-items takes on or off, not {other}", other = other))),
    }
    Ok(if !crate::services::options::auto_items_on(state) {
        "Automatic items are switched off in Settings, Options: replies stay as they are in every topic".into()
    } else if items_q::auto_items_on(&state.pool, thread.topic_id).await? {
        "Questions left in replies become items in this topic. Use /auto-items off to stop".into()
    } else {
        "Questions left in replies stay in the replies in this topic. Use /auto-items on to turn it back on".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPLY: &str = "I fixed the export bug.\n\nDo you want me to **deploy** to prod now? Options: A) yes, B) no, C) tomorrow.\nYou still have to warn Robin.";

    #[test]
    fn the_prompt_quotes_the_reply_and_the_open_items() {
        let p = prompt(&format!("{REPLY}\n{}", "x".repeat(5000)), &[(12, "later".into(), "Renew the certificate".into())], "my-project");
        assert!(p.contains("Reply:\n<<<\nI fixed the export bug.\n"), "{p}");
        assert!(!p.contains(&"x".repeat(REPLY_CHARS)), "the reply is cut");
        assert!(p.contains("Open items of this conversation:\n- #12 [later] Renew the certificate\n"), "{p}");
        assert!(p.contains("\"kind\": \"question\" | \"todo\"") && p.contains("\"quote\"") && p.contains("\"choices\"") && p.contains("At most 3 items"));
        assert!(prompt("hi", &[], "t").contains("Open items of this conversation:\n(none)\n"));
    }

    #[test]
    fn the_prompt_defines_the_two_kinds_and_offers_no_check() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"question\": the person must answer in words or pick between options"), "{p}");
        assert!(!p.contains("\"check\": ") && !p.contains("| \"check\""), "{p}");
        assert!(p.contains("\"todo\": an action only the person can do, with nothing to report back"), "{p}");
        assert!(p.contains("[\"Yes\", \"No\"]"), "{p}");
    }

    const NUMBERED_REPLY: &str = "Before starting the photo export, five points to settle. My choice is in parentheses:\n1. Do the blurry photos go into the export too? (No. They stay in the album.)\n2. Is the caption mandatory? (No, optional.)\n3. Does it need one folder per year? (No, one is enough.)\n4. Should the large pictures be resized? (No, not for now.)\n5. Shall I write to you after each export? (No.)\n\nIf this list suits you, an \"ok\" is enough.";

    #[test]
    fn the_prompt_names_the_topic_splits_numbered_questions_and_skips_another_topics_item() {
        let p = prompt("For billing, a plain \"ok\" in the card is enough if my list suits you.", &[], "my-project");
        assert!(p.contains("An assistant working in the conversation \"my-project\""), "{p}");
        assert!(p.contains("make one \"question\" item per numbered question, up to 6, never one item for the whole list"), "{p}");
        assert!(p.contains("the recommended answer first, marked like \"No (recommended)\""), "{p}");
        assert!(p.contains("Ignore a sentence that sends the person to a question, item or form of another conversation, topic, project or session, or advises about it"), "{p}");
        assert!(p.contains("At most 3 items, or up to 6 for a list of numbered questions"), "{p}");
        assert!(p.contains("Ignore what the assistant asked, sent or will send to someone else"), "{p}");
    }

    #[test]
    fn the_prompt_keeps_announcements_progress_and_the_assistants_own_steps_out_of_the_items() {
        let p = prompt("hi", &[], "t");
        for rule in [
            "Make an item only when the quoted sentence itself asks the person a question or tells them to do something now.",
            "The quote must be that asking sentence, not its context.",
            "if the quote asks nothing of the person, there is no item. When in doubt, no item.",
            "announcements of what the assistant will show, present, send or ask later",
            "work in progress, already done or already authorised",
            "the assistant's or a sub-agent's own next steps and waits",
            "plans, reviews, tests and findings internal to the assistant's work",
            "a line that restates an open item, by its text or by \"item #N\"",
            "never the assistant's own step",
        ] {
            assert!(p.contains(rule), "{rule}\n{p}");
        }
        assert!(p.contains("I will show you its list before sorting, with what it has seen on the archive disk:") && p.contains("gives {\"items\": []}: it announces a plan and asks nothing."), "{p}");
    }

    #[test]
    fn the_prompt_makes_nothing_of_a_request_to_verify_or_of_a_statement_recast_as_a_question() {
        let p = prompt("hi", &[], "t");
        for rule in [
            "A request to verify, look at, try or test something is not a question either: it makes no item at all, whatever its wording.",
            "Never turn a statement into a question: a question item needs a quote that itself asks the person something",
            "even if you could reword it as \"should we ...?\"",
            "A reply that reports a finished dry run, its findings and two caveats, then ends \"Phase 2 is under way: renaming the file in each folder.\" gives {\"items\": []}.",
            "\"Open the page and tell me whether it shows.\" gives {\"items\": []}.",
            "Before answering, remove every item whose quote is not itself addressed to the person as a question or a thing to do",
        ] {
            assert!(p.contains(rule), "{rule}\n{p}");
        }
    }

    #[test]
    fn a_question_copied_from_the_prompts_examples_is_dropped_unless_the_reply_has_it() {
        let ex = "Shall I merge <A> then <B>?";
        let run = |reply: &str| {
            let answer = json!({"items": [{"kind": "question", "text": ex, "quote": "Should I start the merge?", "answer": "yes_no", "choices": ["Yes", "No"]}]}).to_string();
            validate(1, &answer, reply).unwrap().len()
        };
        assert_eq!(run("Should I start the merge?"), 0);
        assert_eq!(run(&format!("{ex} Should I start the merge?")), 1);
    }

    #[test]
    fn a_question_is_kept_only_when_its_quote_asks_or_addresses_the_person() {
        for kept in ["Let me know which one you prefer.", "Do you want me to merge it", "Should I deploy now", "Tell me what to do", "It is your call."] {
            assert!(asks(kept), "{kept}");
        }
        for dropped in [
            "Phase 2 is under way: renaming the file in each folder.",
            "Copying the albums moves on, folder after folder.",
            "The sub-agent has not sent its report yet.",
            "An assistant is preparing the thumbnails, as planned;",
            "The merge is running and will finish soon.",
        ] {
            assert!(!asks(dropped), "{dropped}");
        }
    }

    fn asks(quote: &str) -> bool {
        let answer = json!({"items": [{"kind": "question", "text": "Q", "quote": quote, "answer": "open"}]}).to_string();
        validate(1, &answer, quote).unwrap().len() == 1
    }

    fn found_of(kind: &str, quote: &str) -> usize {
        let answer = json!({"items": [{"kind": kind, "text": "T", "quote": quote, "answer": "yes_no", "choices": ["Yes", "No"]}]}).to_string();
        validate(1, &answer, quote).unwrap().len()
    }

    #[test]
    fn what_a_reply_tells_the_person_to_do_is_no_item() {
        for quote in ["You still have to warn Robin.", "Please tick the rest here.", "Can you merge the PR when ready?", "If it's lit, turn it off."] {
            assert_eq!((found_of("todo", quote), found_of("check", quote)), (0, 0), "{quote}");
        }
        for quote in ["Tell me when you are done with the test page.", "Let me know as soon as it is over.", "Let me know when you are done.", "Tell me once the server can be stopped."] {
            assert_eq!(found_of("question", quote), 0, "{quote}");
        }
        assert_eq!(found_of("question", "Tell me which one you prefer."), 1);
    }

    #[test]
    fn the_prompt_keeps_tell_me_when_sentences_out_of_questions_and_steps_out_of_items() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"Tell me when you are done\", \"let me know when\""), "{p}");
        assert!(p.contains("is never a question: it is no item when it closes a step of the exchange in progress"), "{p}");
        assert!(p.contains("a conditional instruction (") && p.contains("advice, tips and optional extras"), "{p}");
        assert!(p.contains("stays a \"question\" even inside an exchange in progress"), "{p}");
    }

    fn asks_in_list(reply: &str, quote: &str) -> bool {
        let answer = json!({"items": [{"kind": "question", "text": "Q", "quote": quote, "answer": "yes_no", "choices": ["Yes", "No"]}]}).to_string();
        validate(1, &answer, reply).unwrap().len() == 1
    }

    #[test]
    fn a_list_item_is_kept_when_the_paragraph_above_it_asks_for_answers() {
        let asking = "I still need your answers:\n1. `cache=on`: the pages load without waiting;\n2. empty the `tmp` folder.";
        assert!(asks_in_list(asking, "`cache=on`: the pages load without waiting;"));
        let steps = "Then:\n1. I put away the first folder,\n2. I start the second pass.";
        assert!(!asks_in_list(steps, "I put away the first folder,"));
        assert!(!asks_in_list("I need your answers.\n\nI am starting the second pass now.", "I am starting the second pass now."));
    }

    #[test]
    fn a_list_of_five_numbered_questions_makes_five_questions_with_the_recommendation_first() {
        let lines: Vec<&str> = NUMBERED_REPLY.lines().filter(|l| l.starts_with(char::is_numeric)).collect();
        let items: Vec<_> = lines.iter().map(|l| json!({"kind": "question", "text": &l[3..l.find(" (").unwrap()], "quote": &l[3..], "answer": "yes_no", "choices": ["No (recommended)", "Yes"]})).collect();
        let found = validate(1, &json!({"items": items}).to_string(), NUMBERED_REPLY).unwrap();
        assert_eq!(found.len(), 5);
        assert!(found.iter().all(|f| f.choices == ["No (recommended)", "Yes"]), "{found:?}");
        assert_eq!(found[1].text, "Is the caption mandatory?");
        let seven: Vec<_> = (1..=7).map(|i| json!({"kind": "question", "text": format!("Q{i} ?"), "quote": format!("Q{i} ?"), "answer": "yes_no", "choices": ["Yes (recommended)", "No"]})).collect();
        let reply = (1..=7).map(|i| format!("{i}. Q{i} ?")).collect::<Vec<_>>().join("\n");
        assert_eq!(validate(1, &json!({"items": seven}).to_string(), &reply).unwrap().len(), MAX_QUESTIONS);
    }

    #[test]
    fn a_yes_no_question_keeps_its_two_choices() {
        let reply = "Do you want me to deploy?";
        let answer = r#"{"items": [{"kind": "question", "text": "Deploy?", "quote": "Do you want me to deploy?", "answer": "yes_no", "choices": ["Yes", "No"]}]}"#;
        let found = validate(1, answer, reply).unwrap();
        assert_eq!(found[0].choices, vec!["Yes".to_string(), "No".to_string()]);
    }

    #[test]
    fn the_answer_keeps_the_questions_quoted_from_the_reply() {
        let answer = json!({"items": [
            {"kind": "question", "text": "Deploy to prod now?\n  \nsecond line", "quote": "Do you want me to deploy to prod now?", "answer": "options", "choices": ["Yes", "No", "Tomorrow", "yes"]},
            {"kind": "todo", "text": "Warn Robin", "quote": "You still have to warn Robin.", "choices": ["x", "y"]},
        ]})
        .to_string();
        let found = validate(1, &format!("```json\n{answer}\n```"), REPLY).unwrap();
        assert_eq!(
            found,
            vec![
                Found { text: "Deploy to prod now? second line".into(), quote: "Do you want me to deploy to prod now?".into(), choices: vec!["Yes".into(), "No".into(), "Tomorrow".into()] },
            ]
        );
        assert_eq!(validate(1, r#"{"items": []}"#, REPLY).unwrap(), vec![]);
    }

    #[test]
    fn a_question_whose_answer_type_does_not_fit_its_choices_is_kept_as_an_open_question() {
        let item = |answer: Option<&str>, choices: &[&str]| {
            let mut v = json!({"kind": "question", "text": "Deploy?", "quote": "Do you want me to deploy to prod now?", "choices": choices});
            if let Some(a) = answer {
                v["answer"] = json!(a);
            }
            json!({"items": [v]}).to_string()
        };
        let kept = |answer: Option<&str>, choices: &[&str]| validate(1, &item(answer, choices), REPLY).unwrap()[0].choices.len() == choices.len();
        assert!(kept(Some("yes_no"), &["Yes", "No"]));
        assert!(kept(Some("options"), &["A", "B", "C"]));
        assert!(kept(Some("open"), &[]));
        for (answer, choices) in [(Some("yes_no"), vec![]), (Some("yes_no"), vec!["Yes", "No", "Maybe"]), (Some("options"), vec!["A"]), (Some("open"), vec!["Yes", "No"]), (None, vec!["Yes", "No"]), (Some("maybe"), vec!["Yes", "No"])] {
            let found = validate(1, &item(answer, &choices), REPLY).unwrap();
            assert_eq!(found.len(), 1, "{answer:?} {choices:?}");
            assert!(found[0].choices.is_empty(), "{answer:?} {choices:?}");
        }
    }

    #[test]
    fn the_prompt_asks_for_an_answer_type_with_its_rules() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"answer\": \"yes_no\" | \"options\" | \"open\""), "{p}");
        assert!(p.contains("is \"yes_no\" with exactly two labels"), "{p}");
        assert!(p.contains("is \"options\" with their short labels"), "{p}");
        assert!(p.contains("\"open\" only when no list of answers fits"), "{p}");
    }

    #[test]
    fn a_long_text_and_a_long_choice_come_back_whole() {
        let (text, choice) = ("T".repeat(200), "C".repeat(70));
        let reply = "Do you want me to deploy?";
        let answer = json!({"items": [{"kind": "question", "text": &text, "quote": reply, "answer": "yes_no", "choices": [&choice, "No"]}]}).to_string();
        let found = validate(1, &answer, reply).unwrap();
        assert_eq!((found[0].text.as_str(), found[0].choices[0].as_str()), (text.as_str(), choice.as_str()));
        assert!(!found[0].text.contains('…'));
    }

    #[test]
    fn invented_quotes_are_dropped_and_bad_answers_refused() {
        let invented = validate(1, r#"{"items": [{"kind": "question", "text": "Review the PR?", "quote": "Will you review the PR?"}]}"#, REPLY).unwrap();
        assert!(invented.is_empty());
        for bad in [
            "nothing to see",
            r#"{"items": [{"kind": "wish", "text": "t", "quote": "You still have to warn Robin."}]}"#,
            r#"{"items": [{"kind": "question", "text": "  ", "quote": "You still have to warn Robin."}]}"#,
            r#"{"items": [{"kind": "todo", "text": "t", "quote": "q", "extra": 1}]}"#,
            r#"{"found": []}"#,
            r#"{"items": [{"kind": "todo", "text": "t"}]}"#,
        ] {
            assert!(validate(1, bad, REPLY).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_same_question_is_kept_once() {
        let twice = json!({"items": [{"kind": "question", "text": "A ?", "quote": "Shall we do A?", "answer": "open"}, {"kind": "question", "text": "a  ?", "quote": "Shall we do B?", "answer": "open"}]});
        assert_eq!(validate(1, &twice.to_string(), "Shall we do A? Shall we do B?").unwrap().len(), 1);
    }

    #[test]
    fn an_open_item_with_the_same_text_or_sentence_covers_it() {
        let f = Found { text: "Warn Robin".into(), quote: "You still have to warn Robin.".into(), choices: vec![] };
        let row = |text: &str, body: Option<&str>| ItemRow {
            id: 1,
            kind: "later".into(),
            text: text.into(),
            short: text.into(),
            topic_id: Some(1),
            thread_id: Some(1),
            blocking: false,
            state: "open".into(),
            choice: None,
            note: None,
            choices_json: None,
            allow_other: true,
            pending_id: None,
            cmd: None,
            name: None,
            what: None,
            sudo: false,
            body: body.map(String::from),
            source_file: None,
            source_line: None,
            source_text: None,
            run_state: None,
            exit_code: None,
            log_path: None,
            closed_line: None,
            said_json: None,
            closed_fail: false,
            result_json: None,
            target_topic_id: None,
            owner: "person".into(),
            closed_by: None,
            origin: None,
            event_id: None,
            not_before: None,
            after_ids: None,
            task_state: None,
            progress: None,
            task_note: None,
            during_item: None,
            also: None,
            answered_on: None,
            woken_at: None,
            created: 0,
            updated: 0,
        };
        assert!(already_open(&f, &[row("warn  robin", None)]));
        assert!(already_open(&f, &[row("Tell Robin", Some("You still have to  warn Robin."))]));
        assert!(!already_open(&f, &[row("Renew the certificate", None)]));
    }

    #[test]
    fn a_turn_that_pressed_an_item_button_or_asked_in_a_dialog_is_left_alone() {
        let mut r = TurnReply::default();
        r.said("Let me look.");
        r.tool("Bash", &json!({"command": "ls"}));
        assert_eq!(r.text, "");
        r.said("There it is.");
        r.said("  ");
        r.said("Do you approve?");
        assert_eq!((r.text.as_str(), r.asked), ("There it is.\n\nDo you approve?", false));
        r.tool("mcp__nier__signal", &json!({"verb": "status", "text": "x"}));
        assert!(!r.asked, "a status line is no item");
        for (name, input) in [
            ("mcp__nier__signal", json!({"verb": "todo-for-you"})),
            ("mcp__nier__signal", json!({"verb": "question"})),
            ("mcp__nier__signal", json!({"verb": "propose-topic"})),
            ("AskUserQuestion", json!({})),
        ] {
            assert!(asks_person(name, &input), "{name} {input}");
        }
        r.tool("mcp__nier__signal", &json!({"verb": "check-this"}));
        assert!(r.asked);
        r.user_text();
        assert!(r.asked, "a message during the turn keeps what the turn already did");
        r.start(7);
        assert_eq!(r, TurnReply { started: 7, ..TurnReply::default() });
    }

    /// Language cases: the French sentences Nier must recognise, and replies answered in French.
    mod french {
        use super::*;

        const CHOOSE: &str = "The two layouts are ready and you can print them. Which one do you want? I recommend the second.";
        const DEPLOY: &str = "It is tested on the server. Do you want me to deploy it now?";

        fn one(text: &str, quote: &str, choices: &[&str]) -> String {
            let answer = if choices.is_empty() { "open" } else { "options" };
            json!({"items": [{"kind": "question", "text": text, "quote": quote, "answer": answer, "choices": choices}]}).to_string()
        }

        fn french_answer() -> String {
            one("Laquelle des deux mises en page veux-tu pour le reçu ?", "Which one do you want?", &["Une ligne par article", "Les articles par famille"])
        }

        fn english_answer() -> String {
            one("Which of the two receipt layouts do you want?", "Which one do you want?", &["By family (recommended)", "One line per item"])
        }

        /// Reads `reply` with a model that gives these answers in turn, and returns the questions and what it was asked.
        async fn read_with(reply: &str, answers: &[String]) -> (Vec<Found>, Vec<String>) {
            let mut asked = Vec::new();
            let model = |question: String| {
                let answer = answers[asked.len()].clone();
                asked.push(question);
                std::future::ready(Ok(answer))
            };
            let found = read(1, reply, &[], "t", model).await.unwrap();
            (found, asked)
        }

        #[tokio::test]
        async fn two_answers_in_another_language_leave_the_replys_sentence_and_no_choices() {
            let (found, asked) = read_with(CHOOSE, &[french_answer(), french_answer()]).await;
            assert_eq!(found, vec![Found { text: "Which one do you want?".into(), quote: "Which one do you want?".into(), choices: vec![] }]);
            assert_eq!(asked.len(), 2);
            assert!(asked[1].starts_with(&asked[0]) && asked[1].contains("was not written in English"), "{}", asked[1]);
        }

        #[tokio::test]
        async fn a_second_answer_in_the_replys_language_is_the_one_shown() {
            let (found, asked) = read_with(CHOOSE, &[french_answer(), english_answer()]).await;
            assert_eq!(found, validate(1, &english_answer(), CHOOSE).unwrap());
            assert_eq!((asked.len(), found[0].choices.len()), (2, 2));
        }

        #[tokio::test]
        async fn choices_alone_in_another_language_are_asked_again() {
            let mixed = one("Which of the two receipt layouts do you want?", "Which one do you want?", &["Une ligne par article", "Les articles par famille"]);
            let (found, asked) = read_with(CHOOSE, &[mixed.clone(), mixed]).await;
            assert_eq!((asked.len(), found[0].text.as_str(), found[0].choices.len()), (2, "Which of the two receipt layouts do you want?", 0));
        }

        #[tokio::test]
        async fn french_yes_and_no_are_mended_and_kept() {
            let quote = "Do you want me to deploy it now?";
            let (found, asked) = read_with(DEPLOY, &[one("Do you want me to deploy it now?", quote, &["Oui", "Non"])]).await;
            assert_eq!((asked.len(), found[0].choices.join(" ")), (1, "Yes No".to_string()));
            let french = one("Veux-tu que je le déploie sur le serveur ?", quote, &["Oui", "Non"]);
            let (found, asked) = read_with(DEPLOY, &[french.clone(), french]).await;
            assert_eq!((asked.len(), found[0].text.as_str(), found[0].choices.join(" ")), (2, quote, "Yes No".to_string()));
        }

        #[tokio::test]
        async fn a_second_answer_that_is_unusable_or_empty_keeps_the_first_in_the_replys_words() {
            for second in ["no idea", r#"{"items": []}"#] {
                let (found, asked) = read_with(CHOOSE, &[french_answer(), second.to_string()]).await;
                assert_eq!((asked.len(), found[0].text.as_str(), found[0].choices.len()), (2, "Which one do you want?", 0), "{second}");
            }
        }

        #[tokio::test]
        async fn a_reply_of_unknown_language_is_not_asked_again() {
            let reply = "Deploy now?";
            assert_eq!(language_of(reply), None);
            let (_, asked) = read_with(reply, &[one("Veux-tu que je le déploie sur le serveur ?", reply, &["Oui", "Non"])]).await;
            assert_eq!(asked.len(), 1);
        }

        #[test]
        fn the_prompt_ends_by_naming_the_replys_language_outside_its_code_blocks() {
            let english = "\nWrite every text and every choice in English, the language of the reply.";
            assert!(prompt(CHOOSE, &[], "t").ends_with(english));
            assert!(prompt("Deploy?", &[], "t").ends_with("leaves nothing to the person."));
            let french = "Le test est prêt, tu veux que je le lance sur le serveur ?\n```\nwe want the list of the files that you have to keep for the test\n```";
            assert!(prompt(french, &[], "t").ends_with("in French, the language of the reply."));
            assert!(prompt(&format!("{}{CHOOSE}", "x ".repeat(REPLY_CHARS)), &[], "t").ends_with(english), "the whole reply is read, not only what is quoted");
        }

        #[test]
        fn the_prompt_asks_for_every_option_and_a_question_understood_alone() {
            let p = prompt("hi", &[], "t");
            for rule in [
                "every option the reply offers and each combination it names or recommends",
                "the recommended one first and marked, each label saying what it is",
                "that names what is decided, clear without the reply, never cut",
            ] {
                assert!(p.contains(rule), "{rule}\n{p}");
            }
        }

        #[test]
        fn a_question_in_another_language_than_the_reply_shows_the_replys_own_sentence() {
            let run = |text: &str, quote: &str, choices: [&str; 2]| {
                let answer = json!({"items": [{"kind": "question", "text": text, "quote": quote, "answer": "yes_no", "choices": choices}]}).to_string();
                validate(1, &answer, &format!("Done.\n\n{quote}")).unwrap().remove(0)
            };
            let english = "Want me to write **that script** and the recovery page?";
            let found = run("Veux-tu que j'écrive le script et la page de récupération ?", english, ["Oui", "Non"]);
            assert_eq!((found.text.as_str(), found.choices), ("Want me to write that script and the recovery page?", vec!["Yes".to_string(), "No".to_string()]));
            let found = run("Do you want me to run the test on the server?", "Tu veux que je lance le test sur le serveur ?", ["Yes", "No"]);
            assert_eq!((found.text.as_str(), found.choices), ("Tu veux que je lance le test sur le serveur ?", vec!["Oui".to_string(), "Non".to_string()]));
            let reworded = "Do you want me to write the backup script and the recovery page?";
            assert_eq!(run(reworded, english, ["Yes", "No"]).text, reworded);
        }

        #[test]
        fn french_requests_are_kept_and_french_statements_are_not() {
            for kept in ["Tu veux que je déploie ?", "Dis-moi si tu la préfères.", "Il me faut ton accord pour démarrer la copie.", "Confirme que je peux fusionner.", "Choisis l'une des deux options."] {
                assert!(asks(kept), "{kept}");
            }
            for dropped in ["La copie des albums avance, dossier après dossier.", "L'assistant n'a pas encore rendu son rapport."] {
                assert!(!asks(dropped), "{dropped}");
            }
            assert!(asks_in_list("Il me manque encore tes réponses :\n1. vider le dossier `tmp`.", "vider le dossier `tmp`."));
        }

        #[test]
        fn a_sentence_saying_the_assistant_did_not_act_without_the_accord_is_no_request() {
            let text = "Les journaux sont gardés deux semaines.";
            let quote = "**À noter :** l'ancienne galerie occupe encore de la place, et la copie sur le disque externe n'est pas finie. Je la supprimerais plus tard. Rien n'a été effacé sans ton accord.";
            let answer = json!({"items": [{"kind": "question", "text": "Pour la galerie photo, je la publie sur le site du club ou on laisse ?", "quote": quote, "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
            assert!(validate(1, &answer, quote).unwrap().is_empty());
            let answer = json!({"items": [{"kind": "question", "text": text, "quote": quote, "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
            assert!(validate(1, &answer, quote).unwrap().is_empty());
            assert!(!has_marker("Aucune photo n'a été effacée sans ton accord."));
            assert!(!has_marker("Rien avant ton accord."));
            assert!(has_marker("Je le fais si tu es d'accord ?"));
            assert!(has_marker("Il me faut ton accord pour démarrer la copie."));
        }

        #[test]
        fn a_french_tell_me_when_sentence_is_no_question() {
            for quote in ["Dis-moi quand tu as fini avec la page de test.", "Préviens-moi dès que c'est terminé."] {
                assert_eq!(found_of("question", quote), 0, "{quote}");
            }
        }
    }
}
