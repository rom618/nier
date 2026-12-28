use crate::AppState;
use crate::db::items::Owner;
use crate::error::ServiceResult;
use crate::services::agent::MAX_LIST;
use crate::services::agent_lists::{self, ItemFilter, TopicFilter};
use crate::util::net::encode_query;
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
}

impl Question {
    pub fn check(&self) -> Result<(), String> {
        match self {
            Question::Items(q) => agent_lists::check_item_words(q.state.as_deref(), q.kind.as_deref()).map_err(|e| e.to_string()),
            Question::Topics(_) => Ok(()),
        }
    }
}

fn item_filter(q: &ItemQuestion, seen: i64) -> ItemFilter {
    ItemFilter { topic: q.topic.clone(), state: q.state.clone(), kind: q.kind.clone(), owner: q.owner, created_before: q.before_first_seen.then_some(seen), imported: q.imported, private: q.private, limit: None }
}

fn topic_filter(q: &TopicQuestion) -> TopicFilter {
    TopicFilter { q: q.q.clone(), state: q.state.clone(), needs_you: q.needs_you, has_goal: q.has_goal, private: q.private, limit: None }
}

/// Every row that answers the question, without the limit of the routes.
pub async fn rows(state: &AppState, q: &Question, seen: i64) -> ServiceResult<Vec<Row>> {
    Ok(match q {
        Question::Items(q) => agent_lists::items(state, &item_filter(q, seen), usize::MAX).await?.into_iter().map(|i| Row { id: i.id, label: i.short }).collect(),
        Question::Topics(q) => agent_lists::topics(state, &topic_filter(q), usize::MAX).await?.into_iter().map(|t| Row { id: t.id, label: t.name }).collect(),
    })
}

/// The same question as a GET of the agent routes.
pub fn url(q: &Question, seen: i64) -> String {
    let flag = |v: Option<bool>| v.map(|v| v.to_string());
    let most = Some(MAX_LIST.to_string());
    let (path, pairs) = match q {
        Question::Items(q) => {
            let f = item_filter(q, seen);
            let limit = most.filter(|_| !f.open_only());
            ("/api/agent/items", vec![("topic", f.topic), ("state", f.state), ("kind", f.kind), ("owner", f.owner.map(|o| o.as_str().to_string())), ("created_before", f.created_before.map(|t| t.to_string())), ("imported", flag(f.imported)), ("private", flag(f.private)), ("limit", limit)])
        }
        Question::Topics(q) => {
            let f = topic_filter(q);
            ("/api/agent/topics", vec![("q", f.q), ("state", f.state), ("needs_you", flag(f.needs_you)), ("has_goal", flag(f.has_goal)), ("private", flag(f.private)), ("limit", most)])
        }
    };
    let query: Vec<String> = pairs.into_iter().filter_map(|(key, value)| value.map(|v| format!("{key}={}", encode_query(&v)))).collect();
    format!("{path}?{}", query.join("&"))
}
