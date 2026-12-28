//! The browser's control protocol over a byte stream: JSON messages that end with a zero byte.
use serde_json::{Value, json};
use std::collections::VecDeque;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

/// A screenshot of the largest picture kept is under half of it.
pub const MESSAGE_MAX: usize = 32 << 20;
const EVENTS_MAX: usize = 10_000;
const EVENTS_BYTES: usize = 64 << 20;

#[derive(Debug, PartialEq)]
pub enum PipeError {
    Closed,
    Crashed,
    Refused(String),
    TooBig,
}

pub struct Pipe {
    reader: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    partial: Vec<u8>,
    /// The message being read is over `MESSAGE_MAX`: its end is read and dropped.
    over: bool,
    events: VecDeque<(usize, Value)>,
    held: usize,
    size: usize,
    last: i64,
    /// Something the browser said was too big or too much to be kept.
    pub cut: bool,
}

impl Pipe {
    pub fn new(reader: impl AsyncRead + Send + Unpin + 'static, writer: impl AsyncWrite + Send + Unpin + 'static) -> Self {
        Self { reader: BufReader::new(Box::new(reader)), writer: Box::new(writer), partial: Vec::new(), over: false, events: VecDeque::new(), held: 0, size: 0, last: 0, cut: false }
    }

    async fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<i64, PipeError> {
        self.last += 1;
        let mut message = json!({"id": self.last, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.writer.write_all(&bytes).await.map_err(|_| PipeError::Closed)?;
        self.writer.flush().await.map_err(|_| PipeError::Closed)?;
        Ok(self.last)
    }

    /// Cancel safe: what was read of a message stays in `partial`, never more than `MESSAGE_MAX` of it.
    async fn gather(&mut self) -> Result<(), PipeError> {
        loop {
            let chunk = self.reader.fill_buf().await.map_err(|_| PipeError::Closed)?;
            if chunk.is_empty() {
                return Err(PipeError::Closed);
            }
            let end = chunk.iter().position(|b| *b == 0);
            let part = &chunk[..end.unwrap_or(chunk.len())];
            let room = MESSAGE_MAX - self.partial.len();
            self.over |= part.len() > room;
            self.partial.extend_from_slice(&part[..part.len().min(room)]);
            let used = part.len() + usize::from(end.is_some());
            self.reader.consume(used);
            if end.is_some() {
                return Ok(());
            }
        }
    }

    /// Cancel safe, as `gather` is.
    async fn receive(&mut self) -> Result<Value, PipeError> {
        loop {
            self.gather().await?;
            if std::mem::take(&mut self.over) {
                // The browser writes `id` first in an answer, and no event starts with it.
                let answer = self.partial.starts_with(b"{\"id\":");
                self.partial = Vec::new();
                self.cut = true;
                if answer {
                    return Err(PipeError::TooBig);
                }
                continue;
            }
            self.size = self.partial.len();
            let message = serde_json::from_slice::<Value>(&self.partial);
            self.partial.clear();
            let Ok(message) = message else { continue };
            if message["method"] == "Inspector.targetCrashed" {
                return Err(PipeError::Crashed);
            }
            // A dialog blocks the page and whatever waits for it: close it at once, the event still goes to the reader.
            if message["method"] == "Page.javascriptDialogOpening" {
                let accept = message["params"]["type"] == "beforeunload";
                self.send(message["sessionId"].as_str(), "Page.handleJavaScriptDialog", json!({"accept": accept})).await?;
            }
            return Ok(message);
        }
    }

    /// Sends one command and returns its result; the events read meanwhile are kept for `event`.
    pub async fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value, PipeError> {
        let id = self.send(session, method, params).await?;
        loop {
            let mut message = self.receive().await?;
            if message["id"] == id {
                return match message.get("error") {
                    Some(error) => Err(PipeError::Refused(error["message"].as_str().unwrap_or("").to_string())),
                    None => Ok(message["result"].take()),
                };
            }
            if message.get("method").is_some() {
                self.keep(message);
            }
        }
    }

    fn keep(&mut self, event: Value) {
        // The page's load is waited for: losing it would hang the call.
        let full = self.events.len() >= EVENTS_MAX || self.held + self.size > EVENTS_BYTES;
        if full && event["method"] != "Page.loadEventFired" {
            self.cut = true;
            return;
        }
        self.held += self.size;
        self.events.push_back((self.size, event));
    }

    /// An event already read, without waiting.
    pub fn queued(&mut self) -> Option<Value> {
        let (size, event) = self.events.pop_front()?;
        self.held -= size;
        Some(event)
    }

    pub async fn event(&mut self) -> Result<Value, PipeError> {
        if let Some(event) = self.queued() {
            return Ok(event);
        }
        loop {
            let message = self.receive().await?;
            if message.get("method").is_some() {
                return Ok(message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, DuplexStream, ReadHalf, WriteHalf};

    fn rig() -> (Pipe, ReadHalf<DuplexStream>, WriteHalf<DuplexStream>) {
        let (ours, theirs) = tokio::io::duplex(4096);
        let (read, write) = tokio::io::split(ours);
        let (from_us, to_us) = tokio::io::split(theirs);
        (Pipe::new(read, write), from_us, to_us)
    }

    async fn asked(from_us: &mut ReadHalf<DuplexStream>) -> Value {
        let mut bytes = Vec::new();
        while bytes.last() != Some(&0) {
            bytes.push(from_us.read_u8().await.unwrap());
        }
        bytes.pop();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn a_command_names_its_session_and_ends_with_a_zero_byte() {
        let (mut pipe, mut from_us, mut to_us) = rig();
        let browser = async {
            let command = asked(&mut from_us).await;
            to_us.write_all(b"{\"id\":1,\"result\":{\"ok\":true}}\0").await.unwrap();
            command
        };
        let (answer, command) = tokio::join!(pipe.call(Some("s1"), "Page.enable", json!({})), browser);
        assert_eq!(answer.unwrap(), json!({"ok": true}));
        assert_eq!(command, json!({"id": 1, "method": "Page.enable", "params": {}, "sessionId": "s1"}));
    }

    #[tokio::test]
    async fn a_split_message_and_two_in_one_read_are_both_understood() {
        let (mut pipe, _from_us, mut to_us) = rig();
        let browser = async {
            to_us.write_all(b"{\"id\":1,\"resu").await.unwrap();
            tokio::task::yield_now().await;
            to_us.write_all(b"lt\":{\"a\":1}}\0{\"id\":2,\"result\":{\"a\":2}}\0").await.unwrap();
        };
        let ours = async {
            let first = pipe.call(None, "A", json!({})).await.unwrap();
            let second = pipe.call(None, "B", json!({})).await.unwrap();
            (first, second)
        };
        let ((first, second), ()) = tokio::join!(ours, browser);
        assert_eq!((first["a"].as_i64(), second["a"].as_i64()), (Some(1), Some(2)));
    }

    #[tokio::test]
    async fn events_before_an_answer_are_kept_in_order_and_errors_are_told() {
        let (mut pipe, _from_us, mut to_us) = rig();
        to_us.write_all(b"{\"method\":\"one\"}\0{\"method\":\"two\"}\0{\"id\":1,\"result\":{}}\0{\"id\":2,\"error\":{\"message\":\"no such thing\"}}\0").await.unwrap();
        pipe.call(None, "A", json!({})).await.unwrap();
        assert_eq!(pipe.event().await.unwrap()["method"], "one");
        assert_eq!(pipe.event().await.unwrap()["method"], "two");
        assert_eq!(pipe.call(None, "B", json!({})).await, Err(PipeError::Refused("no such thing".into())));
    }

    #[tokio::test]
    async fn an_end_in_the_middle_of_a_message_is_a_closed_pipe() {
        let (mut pipe, _from_us, mut to_us) = rig();
        to_us.write_all(b"{\"id\":1,\"res").await.unwrap();
        to_us.shutdown().await.unwrap();
        assert_eq!(pipe.call(None, "A", json!({})).await, Err(PipeError::Closed));
    }

    #[tokio::test]
    async fn a_message_over_the_limit_is_left_out() {
        let (mut pipe, _from_us, mut to_us) = rig();
        let browser = tokio::spawn(async move {
            let said = format!("{{\"method\":\"big\",\"params\":\"{}\"}}\0{{\"method\":\"small\"}}\0", "x".repeat(33 << 20));
            to_us.write_all(said.as_bytes()).await.unwrap();
            to_us
        });
        assert_eq!(pipe.event().await.unwrap()["method"], "small");
        assert!(pipe.cut);
        browser.await.unwrap();
    }

    #[tokio::test]
    async fn an_answer_over_the_limit_is_an_error_and_events_are_not_kept_without_end() {
        let (mut pipe, _from_us, mut to_us) = rig();
        let browser = tokio::spawn(async move {
            to_us.write_all(format!("{{\"id\":1,\"result\":\"{}\"}}\0", "x".repeat(MESSAGE_MAX)).as_bytes()).await.unwrap();
            let many = "{\"method\":\"one\"}\0".repeat(EVENTS_MAX + 5) + "{\"method\":\"Page.loadEventFired\"}\0{\"id\":2,\"result\":{}}\0";
            to_us.write_all(many.as_bytes()).await.unwrap();
            to_us
        });
        assert_eq!(pipe.call(None, "A", json!({})).await, Err(PipeError::TooBig));
        pipe.cut = false;
        pipe.call(None, "B", json!({})).await.unwrap();
        let kept: Vec<Value> = std::iter::from_fn(|| pipe.queued()).collect();
        assert_eq!((kept.len(), pipe.cut), (EVENTS_MAX + 1, true));
        assert_eq!(kept.last().unwrap()["method"], "Page.loadEventFired");
        browser.await.unwrap();
    }

    #[tokio::test]
    async fn a_crashed_page_ends_the_wait_for_an_answer() {
        let (mut pipe, _from_us, mut to_us) = rig();
        to_us.write_all(b"{\"method\":\"Inspector.targetCrashed\",\"sessionId\":\"s1\"}\0").await.unwrap();
        assert_eq!(pipe.call(Some("s1"), "A", json!({})).await, Err(PipeError::Crashed));
    }

    #[tokio::test]
    async fn waiting_for_an_event_can_be_given_up_without_losing_bytes() {
        let (mut pipe, _from_us, mut to_us) = rig();
        to_us.write_all(b"{\"method\":\"la").await.unwrap();
        assert!(tokio::time::timeout(std::time::Duration::from_millis(20), pipe.event()).await.is_err());
        to_us.write_all(b"te\"}\0").await.unwrap();
        assert_eq!(pipe.event().await.unwrap()["method"], "late");
    }
}
