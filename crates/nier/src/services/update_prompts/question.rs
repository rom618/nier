use crate::AppState;
use crate::db::items::Owner;
use crate::error::ServiceResult;
use crate::services::agent_lists::{self, ItemFilter, TopicFilter};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Question {
    Items(ItemQuestion),
    Topics(TopicQuestion),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemQuestion {
    pub topic: Option<String>,
    pub state: Option<String>,
    pub kind: Option<String>,
    pub owner: Option<Owner>,
    pub imported: Option<bool>,
    pub private: Option<bool>,
    /// Only items older than the day this computer first saw the prompt.
    #[serde(default)]
    pub before_first_seen: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopicQuestion {
    pub q: Option<String>,
    pub state: Option<String>,
    pub needs_you: Option<bool>,
    pub has_goal: Option<bool>,
    pub private: Option<bool>,
}

pub struct Row {
    pub id: i64,
    pub label: String,
    pub topic_id: Option<i64>,
}

impl Question {
    pub fn check(&self) -> Result<(), String> {
        let private = match self {
            Question::Items(q) => q.private,
            Question::Topics(q) => q.private,
        };
        if private == Some(true) {
            return Err("an update never touches private topics: drop private: true".into());
        }
        match self {
            Question::Items(q) => agent_lists::check_item_words(q.state.as_deref(), q.kind.as_deref()).map_err(|e| e.to_string()),
            Question::Topics(_) => Ok(()),
        }
    }
}

fn item_filter(q: &ItemQuestion, seen: i64) -> ItemFilter {
    ItemFilter { topic: q.topic.clone(), state: q.state.clone(), kind: q.kind.clone(), owner: q.owner, created_before: q.before_first_seen.then_some(seen), imported: q.imported, private: Some(false), limit: None }
}

fn topic_filter(q: &TopicQuestion) -> TopicFilter {
    TopicFilter { q: q.q.clone(), state: q.state.clone(), needs_you: q.needs_you, has_goal: q.has_goal, private: Some(false), limit: None }
}

/// Every row that answers the question, without the limit of the routes.
pub async fn rows(state: &AppState, q: &Question, seen: i64) -> ServiceResult<Vec<Row>> {
    Ok(match q {
        Question::Items(q) => agent_lists::items(state, &item_filter(q, seen), usize::MAX).await?.into_iter().map(|i| Row { id: i.id, label: i.short, topic_id: i.topic_id }).collect(),
        Question::Topics(q) => agent_lists::topics(state, &topic_filter(q), usize::MAX).await?.into_iter().map(|t| Row { id: t.id, label: t.name, topic_id: Some(t.id) }).collect(),
    })
}
