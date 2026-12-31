//! The port that takes webhooks from outside and nothing else.
use crate::AppState;
use crate::config::bad_setting;
use crate::http::extra_listener::RETRY;
use crate::services::listeners;
use crate::util::sync::lock;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub const DEFAULT_PORT: u16 = 7343;
/// Calls under way get this long when the port closes.
const STOP_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookStatus {
    Closed,
    Open,
    Error(String),
}

struct Now {
    status: HookStatus,
    bound: Option<u16>,
}

struct Serving {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

pub struct HookPort {
    port: u16,
    retry: Duration,
    now: Arc<Mutex<Now>>,
    serving: tokio::sync::Mutex<Option<Serving>>,
}

impl Default for HookPort {
    fn default() -> Self {
        Self::new(std::env::var("NIER_HOOK_PORT").map_or(DEFAULT_PORT, |v| v.parse().unwrap_or_else(|_| bad_setting("NIER_HOOK_PORT", "not a port number"))))
    }
}

impl HookPort {
    pub fn new(port: u16) -> Self {
        Self::retrying_every(port, RETRY)
    }

    pub fn retrying_every(port: u16, retry: Duration) -> Self {
        Self { port, retry, now: Arc::new(Mutex::new(Now { status: HookStatus::Closed, bound: None })), serving: tokio::sync::Mutex::new(None) }
    }

    /// The port that is open, else the one to be opened.
    pub fn port(&self) -> u16 {
        lock(&self.now).bound.unwrap_or(self.port)
    }

    pub fn status(&self) -> HookStatus {
        lock(&self.now).status.clone()
    }

    /// Why the port cannot be used.
    pub fn error(&self) -> Option<String> {
        match self.status() {
            HookStatus::Error(why) => Some(why),
            _ => None,
        }
    }

    /// Opens or closes the port as the stored outside address says.
    pub async fn apply(&self, state: &AppState) {
        let mut serving = self.serving.lock().await;
        let wanted = match listeners::hook_address(state).await {
            Ok(address) => address.is_some(),
            Err(e) => {
                tracing::warn!(error = %e, "the outside address of the webhooks was not read");
                return;
            }
        };
        let before = self.status();
        if wanted && before == HookStatus::Open {
            return;
        }
        if let Some(Serving { stop, mut task }) = serving.take() {
            let _ = stop.send(());
            if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
                task.abort();
            }
        }
        *lock(&self.now) = Now { status: HookStatus::Closed, bound: None };
        if wanted {
            let first = bind(self.port, &self.now).await;
            let (stop, stopped) = oneshot::channel();
            let task = tokio::spawn(run(self.port, self.retry, self.now.clone(), state.clone(), first, stopped));
            *serving = Some(Serving { stop, task });
        }
        if self.status() != before {
            listeners::port_changed(state).await;
        }
    }
}

/// On this computer only: a tunnel or proxy brings the outside here.
async fn bind(port: u16, now: &Mutex<Now>) -> Option<TcpListener> {
    let bound = TcpListener::bind(("127.0.0.1", port)).await.and_then(|listener| Ok((listener.local_addr()?.port(), listener)));
    match bound {
        Ok((open, listener)) => {
            *lock(now) = Now { status: HookStatus::Open, bound: Some(open) };
            tracing::info!(port = open, "listening for webhooks");
            Some(listener)
        }
        Err(e) => {
            let why = if e.kind() == std::io::ErrorKind::AddrInUse { format!("Port {port} is taken") } else { format!("Port {port} cannot be opened: {e}") };
            tracing::warn!(port, error = %e, "the webhook port could not be opened, retrying");
            *lock(now) = Now { status: HookStatus::Error(why), bound: None };
            None
        }
    }
}

async fn run(port: u16, retry: Duration, now: Arc<Mutex<Now>>, state: AppState, first: Option<TcpListener>, mut stopped: oneshot::Receiver<()>) {
    let router = crate::http::hook::routes().fallback(crate::http::hook::unknown).with_state(state.clone());
    let mut listener = first;
    let listener = loop {
        if let Some(listener) = listener.take() {
            break listener;
        }
        tokio::select! {
            _ = &mut stopped => return,
            _ = tokio::time::sleep(retry) => {}
        }
        listener = bind(port, &now).await;
        if listener.is_some() {
            listeners::port_changed(&state).await;
        }
    };
    let stop = async move {
        let _ = stopped.await;
    };
    if let Err(e) = axum::serve(listener, router).with_graceful_shutdown(stop).await {
        tracing::warn!(port, error = %e, "the webhook port stopped");
        *lock(&now) = Now { status: HookStatus::Error(format!("Port {port} stopped: {e}")), bound: None };
        listeners::port_changed(&state).await;
    }
}
