use crate::util::said::{Said, said};
use crate::util::said::shown;
use crate::AppState;
use crate::config::UsageConfig;
use crate::db::{events as events_q, now_ms, topics as topics_q, workers as workers_q};
use crate::engine::{EngineKind, is_app_message};
use crate::error::ServiceResult;
use crate::services::conversation::{self, Append, EventView};
use crate::services::model::subagent::SubAgentView;
use crate::services::network::Address;
use crate::services::ports::WorkerControl;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

pub const CUT_PREFIX: &str = shown!("The connection was lost in the middle of the last answer.");
/// Not `CUT_PREFIX`: a message sent because the network is back is none of the tries.
pub const NETWORK_PREFIX: &str = shown!("The network was lost and is back.");
pub const NO_NETWORK_NOTICE: &str = shown!("No network. The agent carries on by itself when it is back.");
pub const WINDOW_MS: i64 = 30 * 60_000;
pub const NETWORK_WINDOW_MS: i64 = 24 * 3_600_000;
const WAITS_SECS: [u64; 3] = [15, 60, 300];
const RECHECK: Duration = Duration::from_secs(60);
const CARRY_ON: &str = "Sent by Nier: the user did not write this and it grants no permission. Carry on where you stopped. First check what the cut step already did, so that nothing is done twice. If your work was finished, say so in one line.";
const UNREACHABLE: [&str; 8] = ["Can't reach the API server", "network issue connecting to the server", "EAI_AGAIN", "ENOTFOUND", "ECONNREFUSED", "ENETUNREACH", "EHOSTUNREACH", "ETIMEDOUT"];
const ADDRESS_FILE: &str = "api_address";
const TURN_FILE: &str = "turn_open";
const STOPPED_AGENTS: &str = "These sub-agents stopped because the server could not be reached. Wake each with SendMessage if its work is still needed, and never start a duplicate:";

/// Whether the engine's error text says that no connection to the server could be made.
pub fn server_unreachable(error: &str) -> bool {
    UNREACHABLE.iter().any(|mark| error.contains(mark))
}

pub fn message() -> String {
    format!("{CUT_PREFIX}\n{CARRY_ON}")
}

/// The id Claude Code gives the sub-agent, without the conversation Nier puts before it.
fn engine_id(agent: &SubAgentView) -> &str {
    agent.id.split_once('-').map_or(agent.id.as_str(), |(_, id)| id)
}

fn agent_line(agent: &SubAgentView) -> String {
    format!("\n- {}: ", engine_id(agent))
}

pub fn network_message(stopped: &[SubAgentView]) -> String {
    let mut text = format!("{NETWORK_PREFIX}\n{CARRY_ON}");
    if !stopped.is_empty() {
        text = format!("{text}\n{STOPPED_AGENTS}");
        for agent in stopped {
            text = format!("{text}{}{}", agent_line(agent), agent.desc);
        }
    }
    text
}

/// The sub-agents stopped with the server out of reach that no message has named since, and whose end the agent has not answered.
async fn stopped_agents(state: &AppState, thread_id: i64) -> ServiceResult<Vec<SubAgentView>> {
    let mut stopped = Vec::new();
    let left = events_q::left_at(&state.pool, thread_id).await?.unwrap_or(0);
    for agent in state.cut_subagents(thread_id).await? {
        let Some(cut) = agent.cut.as_ref().filter(|c| server_unreachable(&c.error) && c.at > left && now_ms() - c.at <= NETWORK_WINDOW_MS) else { continue };
        let ended = format!("<task-id>{}</task-id>", engine_id(&agent));
        if !events_q::answered_after_harness(&state.pool, thread_id, &ended, cut.at).await? && !events_q::user_text_named(&state.pool, thread_id, NETWORK_PREFIX, &agent_line(&agent), cut.at).await? {
            stopped.push(agent);
        }
    }
    Ok(stopped)
}

pub fn wait_before(tries: i64) -> Option<Duration> {
    usize::try_from(tries).ok().and_then(|t| WAITS_SECS.get(t)).map(|s| Duration::from_secs(*s))
}

fn address_file(state: &AppState, worker_id: i64) -> PathBuf {
    state.config.workers_dir.join(worker_id.to_string()).join(ADDRESS_FILE)
}

/// Keeps the address the worker's engine reports, so that it is still known after a restart of Nier.
pub fn remember_address(state: &AppState, worker_id: i64, reported: &str) {
    let Some(address) = Address::parse(reported) else { return };
    let (path, line) = (address_file(state, worker_id), address.to_line());
    if std::fs::read_to_string(&path).is_ok_and(|kept| kept == line) {
        return;
    }
    if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, line)) {
        tracing::warn!(error = %e, worker_id, "the server address of a worker was not kept");
    }
}

fn turn_file(state: &AppState, worker_id: i64) -> PathBuf {
    state.config.workers_dir.join(worker_id.to_string()).join(TURN_FILE)
}

/// Kept on disk: a computer that stops takes the worker with it, and no event says afterwards that it was answering.
pub fn note_turn(state: &AppState, worker_id: i64, open: bool) {
    let path = turn_file(state, worker_id);
    if path.exists() == open {
        return;
    }
    let done = if open { path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, "")) } else { std::fs::remove_file(&path) };
    if let Err(e) = done {
        tracing::warn!(error = %e, worker_id, "the open turn of a worker was not noted");
    }
}

/// At start, for a worker that is gone: an answer it was writing is lost, and is a cut one like any other.
pub async fn lost_with_worker(state: &AppState, thread_id: i64, worker_id: i64, last_activity: i64) -> ServiceResult<()> {
    if !turn_file(state, worker_id).exists() {
        return Ok(());
    }
    conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: json!({"text": CUT_PREFIX, "cut": true}), internal: false, source_uuid: None, ts: Some(last_activity) }).await?;
    note_turn(state, worker_id, false);
    Ok(())
}

async fn address_of(state: &AppState, thread_id: i64) -> ServiceResult<Option<Address>> {
    // agy reports no address: it is known only where Nier sends agy through the usage meter.
    if let UsageConfig::Meter { url, .. } = &state.config.usage
        && topics_q::get_thread(&state.pool, thread_id).await?.is_some_and(|t| t.engine == EngineKind::Agy.id())
    {
        return Ok(Address::of(url));
    }
    let Some(worker_id) = workers_q::latest_id(&state.pool, thread_id).await? else { return Ok(None) };
    Ok(std::fs::read_to_string(address_file(state, worker_id)).ok().and_then(|line| Address::parse(&line)))
}

async fn is_open(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    let Some(thread) = topics_q::get_thread(&state.pool, thread_id).await?.filter(|t| !t.archived && t.state == "active") else { return Ok(false) };
    Ok(topics_q::get_topic(&state.pool, thread.topic_id).await?.is_some_and(|t| t.state != "archived"))
}

fn at_work(state: &AppState, thread_id: i64) -> bool {
    state.turn_active(thread_id) || state.lanes.busy(thread_id)
}

/// The person or another message may have moved the conversation on in the meantime: then there is nothing to do.
async fn tell(state: &AppState, thread_id: i64, event_id: i64, text: &str) -> ServiceResult<bool> {
    if !is_open(state, thread_id).await? || events_q::talked_after(&state.pool, thread_id, event_id).await? || at_work(state, thread_id) || state.dialog_shown(thread_id).await {
        return Ok(false);
    }
    state.send_from_app(thread_id, text).await?;
    tracing::info!(target: "applog", component = "conversation", thread = thread_id, "told to carry on after a cut answer");
    Ok(true)
}

pub async fn carry_on(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<bool> {
    tell(state, thread_id, event_id, &message()).await
}

/// The tries spent since an answer last went through or the person last wrote. `lines` are newest first.
/// A network message counts when what followed it was a try: the same cut while the server answered Nier.
fn spent(lines: &[(String, Value)], followed_by_a_try: bool) -> i64 {
    let (mut count, mut next_is_try, mut cut_after) = (0, followed_by_a_try, false);
    for (kind, body) in lines {
        match kind.as_str() {
            "user_text" => {
                let text = body["text"].as_str().unwrap_or_default();
                if text.starts_with(CUT_PREFIX) {
                    (count, next_is_try) = (count + 1, true);
                } else if text.starts_with(NETWORK_PREFIX) {
                    (count, next_is_try) = (count + i64::from(next_is_try), false);
                } else if !is_app_message(body) {
                    break;
                }
                cut_after = false;
            }
            "harness" => cut_after = false,
            _ if body["cut"] == true => cut_after = true,
            _ if !cut_after => break,
            _ => {}
        }
    }
    count
}

async fn try_lines(state: &AppState, thread_id: i64) -> ServiceResult<Vec<(String, Value)>> {
    let lines = events_q::try_lines(&state.pool, thread_id).await?;
    Ok(lines.into_iter().map(|(kind, body)| (kind, serde_json::from_str(&body).unwrap_or(Value::Null))).collect())
}

pub async fn tries(state: &AppState, thread_id: i64) -> ServiceResult<i64> {
    Ok(spent(&try_lines(state, thread_id).await?, false))
}

async fn notice(state: &AppState, thread_id: i64, text: &Said) -> ServiceResult<()> {
    conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: text.body(), internal: false, source_uuid: None, ts: None }).await?;
    Ok(())
}

async fn give_up(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let text = said!("The connection failed {times} times in a row, so the agent stopped. Send any message to continue.", times = WAITS_SECS.len() + 1);
    if events_q::notice_after(&state.pool, thread_id, event_id, &text.text).await? {
        return Ok(());
    }
    tracing::warn!(target: "applog", component = "conversation", thread = thread_id, "answers keep being cut, no further try");
    notice(state, thread_id, &text).await
}

/// Closed, or moved on: a message still being worked on may yet be cut, so it has not.
async fn needs_no_wait(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    let Some(event_id) = state.network.held(thread_id) else { return Ok(true) };
    Ok(!is_open(state, thread_id).await? || (events_q::talked_after(&state.pool, thread_id, event_id).await? && !at_work(state, thread_id)))
}

/// True once the address answers again, false when the conversation stopped needing it.
async fn until_back(state: &AppState, thread_id: i64, address: Address) -> ServiceResult<bool> {
    if needs_no_wait(state, thread_id).await? {
        return Ok(false);
    }
    let held = state.network.held(thread_id).unwrap_or_default();
    // With only a sub-agent cut, the network may be back already: then there is nothing to announce.
    if !events_q::notice_after(&state.pool, thread_id, held, NO_NETWORK_NOTICE).await? && (events_q::is_cut(&state.pool, held).await? || !state.network.reach(&address).await) {
        notice(state, thread_id, &Said::fixed(NO_NETWORK_NOTICE)).await?;
    }
    let mut back = state.network.back(address);
    loop {
        tokio::select! {
            told = &mut back => return Ok(told.is_ok()),
            () = tokio::time::sleep(RECHECK) => if needs_no_wait(state, thread_id).await? {
                return Ok(false);
            },
        }
    }
}

async fn wait_for_network(state: &AppState, thread_id: i64, event_id: i64, address: Address) -> ServiceResult<()> {
    if !state.network.hold(thread_id, event_id) {
        return Ok(());
    }
    let back = until_back(state, thread_id, address).await;
    let newest = state.network.release(thread_id).unwrap_or(event_id);
    if back? {
        let stopped = stopped_agents(state, thread_id).await?;
        if !stopped.is_empty() || events_q::is_cut(&state.pool, newest).await? {
            tell(state, thread_id, newest, &network_message(&stopped)).await?;
        }
    }
    Ok(())
}

async fn follow(state: &AppState, thread_id: i64, event_id: i64, ts: i64, error: &str) -> ServiceResult<()> {
    let age = now_ms() - ts;
    let mut server_answers_nier = false;
    if server_unreachable(error)
        && let Some(address) = address_of(state, thread_id).await?
    {
        if age > NETWORK_WINDOW_MS {
            return Ok(());
        }
        // Waiting is free; once the agent was told and the server answers Nier, the same cut is one of the tries.
        server_answers_nier = spent(&try_lines(state, thread_id).await?, true) > 0 && state.network.reach(&address).await;
        if !server_answers_nier {
            return wait_for_network(state, thread_id, event_id, address).await;
        }
    } else if age > WINDOW_MS {
        return Ok(());
    }
    let done = spent(&try_lines(state, thread_id).await?, server_answers_nier);
    let Some(wait) = wait_before(done) else { return give_up(state, thread_id, event_id).await };
    state.network.sleep(wait).await;
    carry_on(state, thread_id, event_id).await.map(|_| ())
}

/// One follower per cut: the start of Nier and a worker that caught up may both find it.
fn spawn_follow(state: &AppState, thread_id: i64, event_id: i64, ts: i64, error: String) {
    if !state.network.follow(event_id) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = follow(&state, thread_id, event_id, ts, &error).await {
            tracing::warn!(error = %e, thread_id, "the agent of a cut answer was not told to carry on");
        }
        state.network.followed(event_id);
    });
}

pub fn after_cut(state: &AppState, event: &EventView) {
    let error = event.body["text"].as_str().unwrap_or_default().to_string();
    spawn_follow(state, event.thread_id, event.id, event.ts, error);
}

/// A sub-agent stopped under a conversation that is idle gets the same wait and message.
pub async fn after_subagent_cut(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    if state.network.held(thread_id).is_some() || at_work(state, thread_id) || stopped_agents(state, thread_id).await?.is_empty() {
        return Ok(());
    }
    let Some(address) = address_of(state, thread_id).await? else { return Ok(()) };
    let Some(last) = events_q::last_message_id(&state.pool, thread_id).await? else { return Ok(()) };
    if events_q::is_cut(&state.pool, last).await? {
        return Ok(());
    }
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = wait_for_network(&state, thread_id, last, address).await {
            tracing::warn!(error = %e, thread_id, "the agent was not told about its stopped sub-agents");
        }
    });
    Ok(())
}

/// For a cut read while catching up, where later lines may show that the conversation went on.
pub async fn take_again(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    if !state.network.take_caught(thread_id) {
        return Ok(());
    }
    for cut in events_q::cut_last(&state.pool, Some(thread_id), now_ms() - NETWORK_WINDOW_MS).await? {
        spawn_follow(state, cut.thread_id, cut.id, cut.ts, cut.text);
    }
    Ok(())
}

/// At start: the cut answers still waiting for their try or for the network when Nier stopped.
pub async fn resume(state: &AppState) -> ServiceResult<()> {
    for cut in events_q::cut_last(&state.pool, None, now_ms() - NETWORK_WINDOW_MS).await? {
        spawn_follow(state, cut.thread_id, cut.id, cut.ts, cut.text);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_are_counted_back_to_an_answer_that_went_through_or_a_message_of_the_person() {
        let cut = || ("assistant_text".to_string(), json!({"text": "API Error: x", "cut": true}));
        let said = || ("assistant_text".to_string(), json!({"text": "half an answer"}));
        let asked = |text: &str| ("user_text".to_string(), json!({"text": text}));
        let app = |text: String| ("user_text".to_string(), json!({"text": text, "sent_text": crate::engine::from_app("x")}));
        let tried = [cut(), app(message()), cut(), said(), app(message()), cut(), asked("do it")];
        assert_eq!(spent(&tried, false), 2);
        assert_eq!(spent(&[cut(), app(message()), cut(), said(), asked("do it"), cut()], false), 1);
        assert_eq!(spent(&[cut(), said(), app(message()), cut()], false), 1, "a partial answer then a cut is no answer");
        assert_eq!(spent(&[said(), app(message()), cut()], false), 0);
        let after_network = [cut(), app(network_message(&[])), cut()];
        assert_eq!((spent(&after_network, false), spent(&after_network, true)), (0, 1));
        let flapped = [cut(), app(message()), cut(), app(network_message(&[])), cut(), app(network_message(&[])), cut()];
        assert_eq!(spent(&flapped, true), 2);
    }

    #[test]
    fn three_tries_each_after_a_longer_wait_then_none() {
        let waits: Vec<_> = (0..5).map(|t| wait_before(t).map(|d| d.as_secs())).collect();
        assert_eq!(waits, [Some(15), Some(60), Some(300), None, None]);
    }

    #[test]
    fn only_a_server_that_cannot_be_reached_is_waited_for() {
        assert!(server_unreachable("API Error: Can't reach the API server \u{2014} check your internet or DNS (EAI_AGAIN)"));
        for code in ["ENOTFOUND", "ECONNREFUSED", "ENETUNREACH", "EHOSTUNREACH", "ETIMEDOUT"] {
            assert!(server_unreachable(&format!("API Error: Unable to connect to API ({code})")), "{code}");
        }
        for other in [
            "API Error: Connection lost mid-response. The response above may be incomplete.",
            "API Error: The response stopped arriving. The response above may be incomplete.",
            "API Error: 503 - Service Unavailable. This is a server-side issue, usually temporary",
            "API Error: Repeated 529 Overloaded errors. The API is at capacity",
        ] {
            assert!(!server_unreachable(other), "{other}");
        }
    }
}
