use crate::AppState;
use crate::db::items::{self as iq, Owner};
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent::{AgentItem, AgentTopic, agent_topic, clamp_limit, item_view, resolve_topic};
use crate::services::topics::{self, TopicKind};
use std::collections::HashSet;

const ITEM_STATES: &[&str] = &["open", "selected", "closed", "dismissed"];
const ITEM_KINDS: &[&str] = &["question", "permission", "script", "check", "decision", "later", "proposal"];

#[derive(Default)]
pub struct ItemFilter {
    pub topic: Option<String>,
    pub state: Option<String>,
    pub kind: Option<String>,
    pub owner: Option<Owner>,
    pub created_before: Option<i64>,
    pub imported: Option<bool>,
    pub private: Option<bool>,
    pub limit: Option<usize>,
}

#[derive(Default)]
pub struct TopicFilter {
    pub q: Option<String>,
    pub state: Option<String>,
    pub needs_you: Option<bool>,
    pub has_goal: Option<bool>,
    pub private: Option<bool>,
    pub limit: Option<usize>,
}

impl ItemFilter {
    pub fn open_only(&self) -> bool {
        self.state.as_deref().is_none_or(|s| s == "open" || s == "selected")
    }
}

pub fn check_item_words(state: Option<&str>, kind: Option<&str>) -> ServiceResult<()> {
    if state.is_some_and(|s| !ITEM_STATES.contains(&s)) {
        return Err(ServiceError::BadRequest(format!("state must be one of {}", ITEM_STATES.join(", "))));
    }
    if kind.is_some_and(|k| !ITEM_KINDS.contains(&k)) {
        return Err(ServiceError::BadRequest(format!("kind must be one of {}", ITEM_KINDS.join(", "))));
    }
    Ok(())
}

pub async fn item_list(state: &AppState, f: &ItemFilter) -> ServiceResult<Vec<AgentItem>> {
    let take = if f.limit.is_none() && f.open_only() { usize::MAX } else { clamp_limit(f.limit) };
    items(state, f, take).await
}

pub(crate) async fn items(state: &AppState, f: &ItemFilter, take: usize) -> ServiceResult<Vec<AgentItem>> {
    check_item_words(f.state.as_deref(), f.kind.as_deref())?;
    let topic_id = match &f.topic {
        Some(t) => Some(resolve_topic(state, t).await?.id),
        None => None,
    };
    let rows = iq::list(&state.pool, topic_id, None, true).await?;
    let private: HashSet<i64> = match f.private {
        Some(_) => tq::list_topics(&state.pool).await?.into_iter().filter(|t| t.private).map(|t| t.id).collect(),
        None => HashSet::new(),
    };
    let wanted = rows
        .into_iter()
        .filter(|r| match f.state.as_deref() {
            Some(s) => r.state == s,
            None => matches!(r.state.as_str(), "open" | "selected"),
        })
        .filter(|r| f.kind.as_ref().is_none_or(|k| &r.kind == k))
        .filter(|r| f.owner.is_none_or(|o| r.owner == o.as_str()) && f.created_before.is_none_or(|t| r.created < t))
        .filter(|r| f.imported.is_none_or(|i| r.source_file.is_some() == i))
        .filter(|r| f.private.is_none_or(|p| r.topic_id.is_some_and(|t| private.contains(&t)) == p))
        .take(take);
    let mut out = Vec::new();
    for r in wanted {
        out.push(item_view(state, r).await?);
    }
    Ok(out)
}

pub async fn topic_list(state: &AppState, f: &TopicFilter) -> ServiceResult<Vec<AgentTopic>> {
    topics(state, f, clamp_limit(f.limit)).await
}

pub(crate) async fn topics(state: &AppState, f: &TopicFilter, take: usize) -> ServiceResult<Vec<AgentTopic>> {
    let needle = f.q.as_deref().map(str::to_lowercase).filter(|s| !s.is_empty());
    let mut out = Vec::new();
    for t in tq::list_topics(&state.pool).await? {
        if f.state.as_ref().is_some_and(|s| s != &t.state) || needle.as_ref().is_some_and(|n| !t.name.to_lowercase().contains(n)) || f.private.is_some_and(|p| p != t.private) {
            continue;
        }
        if let Some(wanted) = f.has_goal
            && (wanted != t.goal.as_deref().is_some_and(|g| !g.trim().is_empty()) || (!wanted && needs_no_goal(state, &t).await?))
        {
            continue;
        }
        let v = agent_topic(topics::view(state, t).await?, false);
        if f.needs_you.is_some_and(|n| n != v.needs_you) {
            continue;
        }
        out.push(v);
        if out.len() >= take {
            break;
        }
    }
    Ok(out)
}

async fn needs_no_goal(state: &AppState, t: &tq::TopicRow) -> ServiceResult<bool> {
    Ok(t.kind == TopicKind::Chat.as_str() || t.kind == TopicKind::General.as_str() || crate::services::topic_roles::is_update(state, t.id).await?)
}
