use axum::http::StatusCode;
use crate::util::said::said;
use crate::util::said::shown;
use super::file::PromptFile;
use crate::AppState;
use crate::db::items::{self as iq, By, ItemRow, NewItem};
use crate::db::topics as tq;
use crate::db::update_prompts::{self as q, PromptRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{self, ItemView};
use crate::services::stream::StreamMsg;
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

const VERB: &str = "update-prompt";
pub const WORDS_MAX_CHARS: usize = 2000;
pub const GONE: &str = "this version of Nier no longer has this update";
const CHOICES: &str = r#"[{"id":"accept","label":"Accept"},{"id":"later","label":"Later"},{"id":"skip","label":"Skip"}]"#;
const ASK_AGAIN: &str = r#"[{"id":"accept","label":"Run again"},{"id":"skip","label":"Leave it"}]"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChoice {
    Accept,
    Later,
    Skip,
    Stop,
}

impl UpdateChoice {
    fn leads(self, from: &str) -> Option<&'static str> {
        match (self, from) {
            (Self::Accept, "offered" | "later" | "failed" | "skipped") => Some("accepted"),
            (Self::Later, "offered" | "later" | "accepted") => Some("later"),
            (Self::Skip, "offered" | "later" | "accepted" | "failed") => Some("skipped"),
            (Self::Stop, "running") => Some("failed"),
            _ => None,
        }
    }
}

/// The card of a prompt: a row of the rail, in the conversation of this version.
pub async fn offer(state: &AppState, file: &PromptFile, row: &PromptRow) -> ServiceResult<()> {
    let topic_id = crate::services::topics::ensure_update(state).await?;
    let thread_id = conversation(state, topic_id).await?;
    place(state, &row.id, &file.front.title, (topic_id, thread_id), row.state == "offered", CHOICES).await
}

/// A run that did not finish asks again, in its conversation.
pub(super) async fn ask_again(state: &AppState, id: &str) -> ServiceResult<()> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    let Some(thread_id) = row.thread_id else { return Ok(()) };
    let thread = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    place(state, id, &row.title, (thread.topic_id, thread_id), true, ASK_AGAIN).await
}

async fn place(state: &AppState, id: &str, title: &str, (topic_id, thread_id): (i64, i64), blocking: bool, choices: &str) -> ServiceResult<()> {
    let body = json!({"verb": VERB, "id": id}).to_string();
    let n = NewItem { kind: "decision".into(), text: title.to_string(), short: items::short_of(title), topic_id: Some(topic_id), thread_id: Some(thread_id), blocking, choices_json: Some(choices.into()), body: Some(body), ..Default::default() };
    let item = items::create(state, n).await?;
    q::set_card(&state.pool, id, thread_id, item.id).await?;
    state.bus.send(StreamMsg::Topics);
    Ok(())
}

async fn conversation(state: &AppState, topic_id: i64) -> ServiceResult<i64> {
    let title = format!("Update {}", env!("CARGO_PKG_VERSION"));
    let threads = tq::threads_of_topic(&state.pool, topic_id).await?;
    if let Some(thread) = threads.iter().find(|t| t.title == title) {
        return Ok(thread.id);
    }
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    if let Some(first) = threads.first().filter(|t| t.title == topic.name)
        && !q::has_message(&state.pool, first.id).await?
    {
        tq::set_thread_title(&state.pool, first.id, &title).await?;
        return Ok(first.id);
    }
    let engine = crate::services::topic_ops::for_new_thread(state, &topic.default_engine);
    Ok(tq::insert_thread(&state.pool, topic_id, None, &title, 0, engine, now_ms()).await?.id)
}

/// The prompt an item is the card of.
pub(super) fn card_of(item: &ItemRow) -> Option<String> {
    if item.kind != "decision" {
        return None;
    }
    let body: Value = serde_json::from_str(item.body.as_deref()?).ok()?;
    (body.get("verb")?.as_str()? == VERB).then(|| body.get("id")?.as_str().map(str::to_string))?
}

pub async fn answer(state: &AppState, id: &str, choice: UpdateChoice, words: Option<&str>) -> ServiceResult<()> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    let words = words.map(str::trim);
    if words.is_some_and(|w| w.chars().count() > WORDS_MAX_CHARS) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("words must be at most {words_max_chars} characters", words_max_chars = WORDS_MAX_CHARS)));
    }
    let Some(to) = choice.leads(&row.state) else {
        return Err(ServiceError::Told(StatusCode::CONFLICT, said!("not possible: this update is {status}", status = row.state)));
    };
    if choice == UpdateChoice::Accept && !state.update_prompts.iter().any(|f| f.front.id == row.id) {
        return Err(ServiceError::Conflict(GONE.into()));
    }
    if choice == UpdateChoice::Stop {
        return super::run::stop(state, id).await;
    }
    if !q::move_state(&state.pool, id, &row.state, to, words).await? {
        return Err(ServiceError::Conflict(shown!("this update was answered meanwhile").into()));
    }
    show(state, row.item_id, to).await?;
    if choice == UpdateChoice::Accept
        && let Err(e) = super::run::tick(state, now_ms()).await
    {
        tracing::warn!(error = %e, prompt = id, "the update run was not started");
    }
    Ok(())
}

pub(super) async fn show(state: &AppState, item_id: Option<i64>, to: &str) -> ServiceResult<()> {
    if let Some(item_id) = item_id {
        match to {
            "accepted" | "skipped" => iq::close(&state.pool, item_id, to, false, By::Person, now_ms()).await?,
            "later" => {
                iq::reopen(&state.pool, item_id, now_ms()).await?;
                iq::set_blocking(&state.pool, item_id, false, now_ms()).await?;
            }
            _ => {}
        }
        if let Some(item) = iq::get(&state.pool, item_id).await? {
            items::publish(state, item).await?;
        }
    }
    state.bus.send(StreamMsg::Topics);
    Ok(())
}

/// The rail answers a card as the card does: its note is the words, a dismissal is Skip.
pub async fn answer_if_card(state: &AppState, item_id: i64, choice: Option<&str>, note: Option<&str>) -> ServiceResult<Option<ItemView>> {
    let Some(item) = iq::get(&state.pool, item_id).await? else { return Ok(None) };
    let Some(prompt) = card_of(&item) else { return Ok(None) };
    if item.state != "open" {
        return Err(ServiceError::Conflict(shown!("item is not open").into()));
    }
    let choice = match choice {
        Some("accept") => UpdateChoice::Accept,
        Some("later") => UpdateChoice::Later,
        Some("skip") => UpdateChoice::Skip,
        _ => return Err(ServiceError::BadRequest(shown!("choice must be accept, later or skip").into())),
    };
    answer(state, &prompt, choice, note).await?;
    let row = iq::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Some(items::view(state, row).await?))
}
