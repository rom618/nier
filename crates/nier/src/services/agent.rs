use crate::util::said::{ItemSaid, Said, said};
use crate::AppState;
use crate::util::text::clip_chars;
use crate::db::items::{self as iq, NewItem};
pub use crate::db::items::Owner;
use crate::db::topics::{self as tq, TopicRow};
use crate::db::{Tx, now_ms};
use crate::db::item_wake as wq;
use crate::services::change_log::{run_of, writing};
use crate::error::{ServiceError, ServiceResult};
use crate::services::info_change;
use crate::services::item_change;
use crate::services::item_wait::{self, Wait, WaitIn};
use crate::services::items;
use crate::services::topic_files::{self, FileEntry, RawFile};
use crate::services::topics::{self, InfoPatch, TopicKind, TopicView};
use serde::Serialize;
use utoipa::ToSchema;

pub const MAX_LIST: usize = 500;
pub const DEFAULT_LIST: usize = 100;
pub const ITEM_TEXT_MAX: usize = 2000;
pub const AGENT_ITEM_KINDS: &[&str] = &["later", "check"];
const CANDIDATES_MAX: usize = 10;
const NOTES_CLIP_CHARS: usize = 1500;
const AGENT_DIRS: [&str; 2] = [topic_files::IN, topic_files::OUT];

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentThread {
    pub id: i64,
    pub title: String,
    pub state: String,
    pub archived: bool,
    pub last_activity: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentTopic {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub state: String,
    pub updated: i64,
    pub open_items: i64,
    pub blocking_items: i64,
    pub needs_you: bool,
    pub started: bool,
    pub last_activity: Option<i64>,
    pub goal: Option<String>,
    pub doc_page: Option<String>,
    pub default_engine: String,
    pub private: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub threads: Vec<AgentThread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<crate::db::topics::MovedTo>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentItem {
    pub id: i64,
    pub kind: String,
    pub short: String,
    pub text: String,
    pub topic_id: Option<i64>,
    pub state: String,
    pub blocking: bool,
    pub created: i64,
    pub closed_line: Option<String>,
    pub owner: String,
    pub not_before: Option<i64>,
    pub after_item: Option<i64>,
    pub due: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ItemOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<AgentItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl ItemOut {
    fn applied(changed: bool, item: AgentItem) -> Self {
        ItemOut { id: None, dry_run: false, changed, item: Some(item), plan: Vec::new(), hint: None }
    }

    fn dry(item: Option<AgentItem>, plan: Option<String>, nothing: String) -> Self {
        let hint = if plan.is_some() { "nothing changed yet; send dry_run false to apply".to_string() } else { nothing };
        ItemOut { id: None, dry_run: true, changed: false, item, plan: plan.into_iter().collect(), hint: Some(hint) }
    }

    fn already(dry_run: bool, item: AgentItem, nothing: String) -> Self {
        if dry_run { Self::dry(Some(item), None, nothing) } else { Self::applied(false, item) }
    }
}

pub fn clamp_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_LIST).clamp(1, MAX_LIST)
}

fn candidate(t: &TopicRow) -> String {
    format!("{} {} ({}, {})", t.id, t.name, t.kind, t.state)
}

pub fn pick_topic(all: &[TopicRow], reference: &str) -> ServiceResult<TopicRow> {
    let r = reference.trim();
    if r.is_empty() {
        return Err(ServiceError::BadRequest("a topic id or name is required".into()));
    }
    if let Ok(id) = r.parse::<i64>()
        && let Some(t) = all.iter().find(|t| t.id == id)
    {
        return Ok(t.clone());
    }
    if let Some(t) = all.iter().find(|t| t.name == r) {
        return Ok(t.clone());
    }
    let lower = r.to_lowercase();
    let folded: Vec<&TopicRow> = all.iter().filter(|t| t.name.to_lowercase() == lower).collect();
    if folded.len() == 1 {
        return Ok(folded[0].clone());
    }
    let pool: Vec<&TopicRow> = if folded.len() > 1 { folded } else { all.iter().filter(|t| t.name.to_lowercase().contains(&lower)).collect() };
    match pool.len() {
        0 => Err(ServiceError::NotFound),
        _ => Err(ServiceError::Ambiguous(format!("no exact topic {r}; candidates found"), pool.iter().take(CANDIDATES_MAX).map(|t| candidate(t)).collect())),
    }
}

pub async fn resolve_topic(state: &AppState, reference: &str) -> ServiceResult<TopicRow> {
    let all = tq::list_topics(&state.pool).await?;
    let lower = reference.trim().to_lowercase();
    if lower == "general"
        && !all.iter().any(|t| t.name.to_lowercase() == lower)
        && let Some(general) = tq::general_topic(&state.pool).await?
    {
        return Ok(general);
    }
    if lower == "general" && !all.iter().any(|t| t.name.to_lowercase() == lower) {
        let mut chats = all.iter().filter(|t| t.kind == "chat");
        if let (Some(chat), None) = (chats.next(), chats.next()) {
            return Ok(chat.clone());
        }
    }
    pick_topic(&all, reference)
}

pub(crate) fn agent_topic(v: TopicView, with_detail: bool) -> AgentTopic {
    let t = v.topic;
    AgentTopic {
        id: t.id,
        name: t.name,
        kind: t.kind,
        state: t.state,
        updated: t.updated,
        open_items: v.open_items,
        blocking_items: v.blocking_items,
        needs_you: v.needs_you,
        started: v.started,
        last_activity: v.last_activity,
        goal: t.goal,
        doc_page: t.doc_page,
        default_engine: t.default_engine,
        private: t.private,
        notes: if with_detail { t.notes.map(|n| clip_chars(&n, NOTES_CLIP_CHARS)) } else { None },
        threads: v.threads.into_iter().map(|th| AgentThread { id: th.thread.id, title: th.thread.title, state: th.thread.state, archived: th.thread.archived, last_activity: th.last_activity }).collect(),
        last_line: if with_detail { v.last_line.map(|l| l.chars().take(300).collect()) } else { None },
        moved_to: v.moved_to,
    }
}

pub async fn topic_get(state: &AppState, reference: &str) -> ServiceResult<AgentTopic> {
    let t = resolve_topic(state, reference).await?;
    Ok(agent_topic(topics::view(state, t).await?, true))
}

pub async fn topic_info(state: &AppState, reference: &str, patch: InfoPatch, actor: &str, dry_run: bool) -> ServiceResult<TopicOut> {
    let t = resolve_topic(state, reference).await?;
    let before = (t.goal.clone(), t.notes.clone(), t.doc_page.clone());
    if dry_run {
        let after = topics::checked_info(state, &t, patch)?;
        let topic = agent_topic(topics::view(state, t.clone()).await?, true);
        let (plan, hint) = if after == before {
            (Vec::new(), format!("nothing to do: info of {} is already as asked", t.name))
        } else {
            let fields: Vec<&str> = [("goal", before.0 != after.0), ("notes", before.1 != after.1), ("doc_page", before.2 != after.2)]
                .iter()
                .filter(|f| f.1)
                .map(|f| f.0)
                .collect();
            (vec![format!("set {} of {}", fields.join(", "), t.name)], "nothing changed yet; send dry_run false to apply".to_string())
        };
        return Ok(TopicOut { id: None, dry_run: true, changed: false, topic: Some(topic), plan, hint: Some(hint) });
    }
    let (v, applied) = info_change::set(state, t.id, patch, actor).await?;
    let mut out = TopicOut::applied(applied.is_some(), agent_topic(v, true));
    out.id = applied;
    out.hint = applied.map(|id| format!("undo with POST /api/agent/undo/{id} (dry_run false to apply)"));
    Ok(out)
}

pub async fn folder_list(state: &AppState, reference: &str, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    if !AGENT_DIRS.contains(&dir) {
        return Err(ServiceError::BadRequest(format!("dir must be one of {}", AGENT_DIRS.join(", "))));
    }
    let t = resolve_topic(state, reference).await?;
    topic_files::list(state, t.id, dir).await
}

pub async fn folder_raw(state: &AppState, reference: &str, path: &str) -> ServiceResult<RawFile> {
    let first = path.split('/').next().unwrap_or("");
    if !AGENT_DIRS.contains(&first) {
        return Err(ServiceError::BadRequest(format!("path must start with {}", AGENT_DIRS.join("/ or ") + "/")));
    }
    let t = resolve_topic(state, reference).await?;
    topic_files::read_raw(state, t.id, path).await
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TopicOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<AgentTopic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl TopicOut {
    fn applied(changed: bool, topic: AgentTopic) -> Self {
        TopicOut { id: None, dry_run: false, changed, topic: Some(topic), plan: Vec::new(), hint: None }
    }
}

pub async fn topic_create(state: &AppState, name: &str, kind: &str, initial_state: Option<&str>, goal: Option<&str>, engine: Option<&str>, dry_run: bool) -> ServiceResult<TopicOut> {
    let name = topics::valid_name(name)?;
    if let Some(e) = engine.filter(|e| !crate::services::topic_ops::is_engine(e)) {
        return Err(ServiceError::BadRequest(format!("unknown engine {e}")));
    }
    crate::services::topic_ops::check_new(state, engine.unwrap_or_default())?;
    let kind = match kind {
        "area" => TopicKind::Area,
        "task" => TopicKind::Task,
        _ => return Err(ServiceError::BadRequest("kind must be area or task".into())),
    };
    if initial_state.is_some_and(|s| !matches!(s, "active" | "paused")) {
        return Err(ServiceError::BadRequest("state must be active or paused".into()));
    }
    if let Some(existing) = tq::get_topic_by_name(&state.pool, &name).await? {
        let topic = topic_get(state, &existing.id.to_string()).await?;
        if dry_run {
            let hint = Some(format!("nothing to do: topic {} exists (id {})", topic.name, topic.id));
            return Ok(TopicOut { id: None, dry_run: true, changed: false, topic: Some(topic), plan: Vec::new(), hint });
        }
        return Ok(TopicOut::applied(false, topic));
    }
    let goal = goal.map(str::trim).filter(|g| !g.is_empty());
    if goal.is_some_and(|g| g.chars().count() > topics::GOAL_MAX_CHARS || g.contains('\n')) {
        return Err(ServiceError::BadRequest(format!("goal must be one line of at most {} characters", topics::GOAL_MAX_CHARS)));
    }
    if dry_run {
        let mut extras = Vec::new();
        extras.extend(initial_state.filter(|s| *s != "active").map(str::to_string));
        extras.extend(goal.map(|g| format!("goal: {g}")));
        extras.extend(engine.map(|e| format!("engine: {e}")));
        let tail = if extras.is_empty() { String::new() } else { format!(" ({})", extras.join(", ")) };
        let plan = vec![format!("create {} topic {name}{tail}", if kind == TopicKind::Area { "area" } else { "task" })];
        return Ok(TopicOut { id: None, dry_run: true, changed: false, topic: None, plan, hint: Some("nothing changed yet; send dry_run false to apply".into()) });
    }
    let view = topics::create_with_engine(state, &name, kind, None, engine).await?;
    if let Some(s) = initial_state.filter(|s| *s != "active") {
        tq::set_topic_state(&state.pool, view.topic.id, s, now_ms()).await?;
    }
    if let Some(g) = goal {
        topics::set_info(state, view.topic.id, InfoPatch { goal: Some(g.into()), ..Default::default() }).await?;
    }
    if initial_state.is_some_and(|s| s != "active") || goal.is_some() {
        state.bus.send(crate::services::stream::StreamMsg::Topics);
    }
    Ok(TopicOut::applied(true, topic_get(state, &view.topic.id.to_string()).await?))
}

pub async fn thread_events(state: &AppState, thread_id: i64, after: Option<i64>, limit: Option<usize>) -> ServiceResult<Vec<crate::services::conversation::EventView>> {
    tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let after_seq = match after {
        None | Some(0) => 0,
        Some(id) => crate::db::events::seq_in_thread(&state.pool, thread_id, id).await?.ok_or_else(|| ServiceError::BadRequest("after is not an event of that thread".into()))?,
    };
    let rows = crate::db::events::visible_after_seq(&state.pool, thread_id, after_seq, clamp_limit(limit) as i64).await?;
    Ok(rows.into_iter().map(crate::services::conversation::EventView::from).collect())
}

pub async fn item_view(state: &AppState, r: iq::ItemRow) -> ServiceResult<AgentItem> {
    let due = item_wait::due(state, &r, now_ms()).await?;
    let before = item_wait::before_of(state, &r).await?;
    let after_item = before.iter().find(|b| !item_wait::is_over(b)).map(|b| b.id).or_else(|| r.after().first().copied());
    Ok(AgentItem { id: r.id, kind: r.kind, short: r.short, text: r.text, topic_id: r.topic_id, state: r.state, blocking: r.blocking, created: r.created, closed_line: r.closed_line, owner: r.owner, not_before: r.not_before, after_item, due })
}

pub async fn item_create(state: &AppState, topic: &str, kind: &str, text: &str, owner: iq::Owner, thread_id: Option<i64>, wait: &WaitIn, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    if !AGENT_ITEM_KINDS.contains(&kind) {
        return Err(ServiceError::BadRequest("kind must be later or check".into()));
    }
    let text = text.trim();
    if text.is_empty() || text.chars().count() > ITEM_TEXT_MAX {
        return Err(ServiceError::BadRequest(format!("text must be 1 to {ITEM_TEXT_MAX} characters")));
    }
    if !wait.is_empty() && owner != iq::Owner::Agent {
        return Err(ServiceError::BadRequest("only a to-do with owner agent can wait".into()));
    }
    let topic = resolve_topic(state, topic).await?;
    if owner == iq::Owner::Agent {
        may_give_todo(state, thread_id, topic.id).await?;
    }
    let n = NewItem { kind: kind.into(), short: items::short_of(text), text: text.into(), topic_id: Some(topic.id), thread_id, allow_other: true, choices_json: Some(r#"[{"id":"done","label":"Done"}]"#.into()), owner, ..Default::default() };
    if let Some(existing) = items::find_open_same(state, &n, kind).await? {
        if let Some(run) = run_of(actor)
            && !crate::db::update_runs::touches(&state.pool, run, actor, existing.id, existing.topic_id).await?
        {
            return Err(ServiceError::Forbidden(format!("item {} is already open with these words and is not one of this update's", existing.id)));
        }
        let nothing = format!("nothing to do: item {} is already open with this text", existing.id);
        if wait.is_empty() {
            return Ok(ItemOut::already(dry_run, item_view(state, existing).await?, nothing));
        }
        return item_rewait(state, existing, wait, nothing, actor, dry_run).await;
    }
    let wait = if wait.is_empty() { None } else { Some(item_wait::check(state, None, Some(topic.id), wait).await?) };
    if dry_run {
        let mut plan = format!("add a {kind} item for the {} to {}: {}", n.owner.as_str(), topic.name, n.short);
        if let Some(wait) = wait {
            plan.push_str(&wait_note(state, &wait).await?);
        }
        return Ok(ItemOut::dry(None, Some(plan), String::new()));
    }
    let mut tx = writing(state, actor, Some(topic.id)).await?;
    let id = iq::insert_in(&mut tx, &n, now_ms()).await?;
    if let Some(wait) = wait
        && !wq::set_wait_in(&mut tx, id, wait.not_before, &wait.after, now_ms()).await?
    {
        return Err(item_raced());
    }
    recorded(state, tx, "item_add", None, id, |row| said!("created {kind} item {id}: {short}", kind = Said::word(&row.kind), id = row.id, short = row.short), actor).await
}

async fn wait_note(state: &AppState, wait: &Wait) -> ServiceResult<String> {
    let text = item_wait::describe_new(state, wait, now_ms()).await?;
    Ok(format!(" (wait: {})", text.as_deref().unwrap_or("none")))
}

async fn item_rewait(state: &AppState, row: iq::ItemRow, input: &WaitIn, nothing: String, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let wait = item_wait::check(state, Some(&row), row.topic_id, input).await?;
    if wait == Wait::of(&row) {
        return Ok(ItemOut::already(dry_run, item_view(state, row).await?, nothing));
    }
    if dry_run {
        let plan = format!("set the wait of item {}: {}{}", row.id, row.short, wait_note(state, &wait).await?);
        return Ok(ItemOut::dry(Some(item_view(state, row).await?), Some(plan), String::new()));
    }
    let mut tx = writing(state, actor, row.topic_id).await?;
    if !wq::set_wait_in(&mut tx, row.id, wait.not_before, &wait.after, now_ms()).await? {
        return Err(item_raced());
    }
    recorded(state, tx, "item_update", Some(&row), row.id, |after| said!("set the wait of item {id}: {short}", id = after.id, short = after.short), actor).await
}

async fn own_item(state: &AppState, id: i64) -> ServiceResult<iq::ItemRow> {
    own_item_if(state, id, false).await
}

async fn own_item_if(state: &AppState, id: i64, closing: bool) -> ServiceResult<iq::ItemRow> {
    let row = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if let Some(file) = &row.source_file {
        let gone = closing && !crate::services::items::source_line_open(file, row.source_text.as_deref());
        if !gone {
            return Err(ServiceError::Forbidden(format!("item {id} is a TODO line imported from {file}; only the user changes it, and agents close it once the line is ticked or gone from that file")));
        }
    }
    Ok(row)
}

fn item_raced() -> ServiceError {
    ServiceError::Conflict("the item changed since you read it".into())
}

/// Reads the item as written, logs the change and commits both; a run's agent to-do wakes nobody.
async fn recorded(state: &AppState, mut tx: Tx, action: &str, before: Option<&iq::ItemRow>, id: i64, summary: impl FnOnce(&iq::ItemRow) -> Said, actor: &str) -> ServiceResult<ItemOut> {
    if run_of(actor).is_some() {
        iq::mark_woken_in(&mut tx, id, now_ms()).await?;
    }
    let after = iq::get_in(&mut tx, id).await?.ok_or(ServiceError::NotFound)?;
    let applied = item_change::record(&mut tx, action, before, &after, &summary(&after), actor).await?;
    tx.commit().await?;
    items::publish(state, after.clone()).await?;
    let mut out = ItemOut::applied(true, item_view(state, after).await?);
    out.id = Some(applied);
    out.hint = Some(format!("undo with POST /api/agent/undo/{applied} (dry_run false to apply)"));
    Ok(out)
}

pub async fn item_close(state: &AppState, id: i64, note: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item_if(state, id, true).await?;
    if !matches!(row.state.as_str(), "open" | "selected") {
        let nothing = format!("nothing to do: item {id} is already closed");
        return Ok(ItemOut::already(dry_run, item_view(state, row).await?, nothing));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(ITEM_TEXT_MAX).collect::<String>());
    let said = said!("closed by the agent: {note}", note = note.unwrap_or_else(|| row.short.clone()));
    let line = said.text.clone();
    if dry_run {
        return Ok(ItemOut::dry(Some(item_view(state, row.clone()).await?), Some(format!("close item {id}: {}", row.short)), String::new()));
    }
    let mut tx = writing(state, actor, row.topic_id).await?;
    let now = now_ms();
    if !iq::close_from_in(&mut tx, id, &row.state, &line, iq::By::Agent, now).await? {
        return Err(item_raced());
    }
    iq::say(&mut tx, id, &ItemSaid { text: None, closed_line: Some(said) }).await?;
    if run_of(actor).is_some() {
        wq::mark_waiting_on_woken_in(&mut tx, id, now).await?;
    }
    recorded(state, tx, "item_close", Some(&row), id, |after| said!("closed item {id}: {short}", id = id, short = after.short), actor).await
}

pub async fn item_reopen(state: &AppState, id: i64, from: Option<i64>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item(state, id).await?;
    if matches!(row.state.as_str(), "open" | "selected") {
        let nothing = format!("nothing to do: item {id} is already open");
        return Ok(ItemOut::already(dry_run, item_view(state, row).await?, nothing));
    }
    if let Some(topic_id) = row.topic_id.filter(|_| row.owner == iq::Owner::Agent.as_str()) {
        may_give_todo(state, from, topic_id).await?;
    }
    if dry_run {
        return Ok(ItemOut::dry(Some(item_view(state, row.clone()).await?), Some(format!("reopen item {id}: {}", row.short)), String::new()));
    }
    let mut tx = writing(state, actor, row.topic_id).await?;
    if !iq::reopen_in(&mut tx, id, now_ms()).await? {
        return Err(ServiceError::Conflict("an open item with the same source exists".into()));
    }
    recorded(state, tx, "item_reopen", Some(&row), id, |after| said!("reopened item {id}: {short}", id = id, short = after.short), actor).await
}

/// Chat hands work to a topic by a route card only, never through the to-dos of its sessions; nier-update takes none from outside it.
async fn may_give_todo(state: &AppState, from: Option<i64>, topic_id: i64) -> ServiceResult<()> {
    let from = match from {
        Some(id) => tq::get_thread(&state.pool, id).await?.map(|t| t.topic_id),
        None => None,
    };
    if from != Some(topic_id) {
        crate::services::topic_roles::ensure_not_update(state, topic_id).await?;
    }
    let (Some(from), Some(chat)) = (from, tq::chat_topic(&state.pool).await?) else { return Ok(()) };
    if topic_id != chat.id && from == chat.id {
        return Err(ServiceError::Forbidden(crate::services::topic_messages::CHAT_USES_ROUTE.into()));
    }
    Ok(())
}

pub async fn item_update(state: &AppState, id: i64, text: Option<&str>, topic: Option<&str>, wait: &WaitIn, from: Option<i64>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    if text.is_none() && topic.is_none() && wait.is_empty() {
        return Err(ServiceError::BadRequest("give text, topic, not_before or after_item".into()));
    }
    let row = own_item(state, id).await?;
    if !matches!(row.state.as_str(), "open" | "selected") {
        return Err(ServiceError::Conflict("only an open item can be updated".into()));
    }
    let new_text = match text.map(str::trim) {
        Some(t) if t.is_empty() || t.chars().count() > ITEM_TEXT_MAX => {
            return Err(ServiceError::BadRequest(format!("text must be 1 to {ITEM_TEXT_MAX} characters")));
        }
        Some(t) => t.to_string(),
        None => row.text.clone(),
    };
    let new_topic = match topic {
        Some(t) => Some(resolve_topic(state, t).await?.id),
        None => row.topic_id,
    };
    let Some(new_topic) = new_topic else {
        return Err(ServiceError::BadRequest("the item has no topic: give topic".into()));
    };
    if row.owner == iq::Owner::Agent.as_str() {
        may_give_todo(state, from, row.topic_id.unwrap_or(new_topic)).await?;
        may_give_todo(state, from, new_topic).await?;
    }
    let new_wait = if wait.is_empty() { Wait::of(&row) } else { item_wait::check(state, Some(&row), Some(new_topic), wait).await? };
    let rewritten = new_text != row.text || Some(new_topic) != row.topic_id;
    let rewaited = new_wait != Wait::of(&row);
    if !rewritten && !rewaited {
        let nothing = format!("nothing to do: item {id} is already as asked");
        return Ok(ItemOut::already(dry_run, item_view(state, row).await?, nothing));
    }
    if dry_run {
        let note = if rewaited { wait_note(state, &new_wait).await? } else { String::new() };
        return Ok(ItemOut::dry(Some(item_view(state, row.clone()).await?), Some(format!("update item {id}: {}{note}", row.short)), String::new()));
    }
    let short = if new_text == row.text { row.short.clone() } else { items::short_of(&new_text) };
    let mut tx = writing(state, actor, row.topic_id).await?;
    if rewritten && !iq::set_text_topic_in(&mut tx, id, &row.state, &new_text, &short, new_topic, now_ms()).await? {
        return Err(item_raced());
    }
    if rewaited && !wq::set_wait_in(&mut tx, id, new_wait.not_before, &new_wait.after, now_ms()).await? {
        return Err(item_raced());
    }
    recorded(state, tx, "item_update", Some(&row), id, |after| said!("updated item {id}: {short}", id = id, short = after.short), actor).await
}

pub async fn item_owner(state: &AppState, id: i64, owner: iq::Owner, from: Option<i64>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item(state, id).await?;
    if !AGENT_ITEM_KINDS.contains(&row.kind.as_str()) {
        return Err(ServiceError::BadRequest("only later and check items change owner".into()));
    }
    if !matches!(row.state.as_str(), "open" | "selected") {
        return Err(ServiceError::Conflict("only an open item changes owner".into()));
    }
    let Some(topic_id) = row.topic_id else {
        return Err(ServiceError::BadRequest("the item has no topic: give it one with update".into()));
    };
    let who = if owner == iq::Owner::Agent { "the agent" } else { "the person" };
    if row.owner == owner.as_str() {
        let nothing = format!("nothing to do: item {id} is already for {who}");
        return Ok(ItemOut::already(dry_run, item_view(state, row).await?, nothing));
    }
    if owner == iq::Owner::Agent {
        may_give_todo(state, from, topic_id).await?;
    }
    if dry_run {
        let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
        let effect = if owner == iq::Owner::Agent { format!("it leaves the user's Later list for the tasks of {}", topic.name) } else { format!("it leaves the tasks of {} for the user's Later list", topic.name) };
        return Ok(ItemOut::dry(Some(item_view(state, row).await?), Some(format!("give item {id} to {who}: {effect}")), String::new()));
    }
    let mut tx = writing(state, actor, Some(topic_id)).await?;
    if !iq::set_owner_in(&mut tx, id, &row.state, owner.as_str(), now_ms()).await? {
        return Err(item_raced());
    }
    recorded(state, tx, "item_owner", Some(&row), id, |after| said!("gave item {id} to {who}: {short}", id = id, who = Said::word(who), short = after.short), actor).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(id: i64, name: &str) -> TopicRow {
        TopicRow { id, name: name.into(), kind: "task".into(), state: "active".into(), folder: String::new(), perm_mode: "auto".into(), created: 0, updated: 0, goal: None, notes: None, doc_page: None, private: false, default_engine: "claude-code".into() }
    }

    #[test]
    fn exact_id_and_name_win() {
        let all = vec![topic(1, "notes"), topic(2, "notes-old"), topic(3, "7")];
        assert_eq!(pick_topic(&all, "2").unwrap().name, "notes-old");
        assert_eq!(pick_topic(&all, "notes").unwrap().id, 1);
        assert_eq!(pick_topic(&all, "7").unwrap().id, 3);
        assert_eq!(pick_topic(&all, "NOTES").unwrap().id, 1);
    }

    #[test]
    fn a_partial_name_is_ambiguous_never_guessed() {
        let all = vec![topic(1, "notes"), topic(2, "notes-old"), topic(3, "reviewer")];
        match pick_topic(&all, "note") {
            Err(ServiceError::Ambiguous(_, c)) => assert_eq!(c.len(), 2),
            other => panic!("{other:?}"),
        }
        match pick_topic(&all, "revi") {
            Err(ServiceError::Ambiguous(_, c)) => assert_eq!(c.len(), 1),
            other => panic!("{other:?}"),
        }
        assert!(matches!(pick_topic(&all, "zzz"), Err(ServiceError::NotFound)));
        assert!(matches!(pick_topic(&all, " "), Err(ServiceError::BadRequest(_))));
    }

    #[test]
    fn case_clash_is_ambiguous() {
        let all = vec![topic(1, "Foo"), topic(2, "foO")];
        assert!(matches!(pick_topic(&all, "foo"), Err(ServiceError::Ambiguous(..))));
    }

    #[test]
    fn limits_are_clamped() {
        assert_eq!(clamp_limit(None), DEFAULT_LIST);
        assert_eq!(clamp_limit(Some(0)), 1);
        assert_eq!(clamp_limit(Some(10_000)), MAX_LIST);
    }
}
