//! Pictures of a page, taken by a browser in a container made for the call and removed after it.
pub mod container;
pub mod files;
pub mod guard;
pub mod image;
pub mod page;
pub mod pipe;
pub mod request;
pub mod save;

use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_files::Areas;
use container::{Container, Ended, Launch};
use guard::Refused;
use pipe::PipeError;
use request::{Page, Request, Size, Theme, When};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::{Instant, timeout_at};

pub const DEADLINE: Duration = Duration::from_secs(45);
const AT_ONCE: usize = 2;

/// What all the calls of one Nier share.
pub struct Shared {
    pub slots: Semaphore,
    pub download: std::sync::Mutex<image::Download>,
}

impl Default for Shared {
    fn default() -> Self {
        Self { slots: Semaphore::new(AT_ONCE), download: Default::default() }
    }
}

/// Why the work in the browser stopped.
#[derive(Debug)]
pub enum Fault {
    Pipe(PipeError),
    Said(String),
}

impl From<PipeError> for Fault {
    fn from(e: PipeError) -> Self {
        Fault::Pipe(e)
    }
}

const OUT_OF_MEMORY: &str = "The browser ran out of its 1 GB of memory.";

fn explain(fault: Fault, ended: &Ended) -> ServiceError {
    let text = match fault {
        Fault::Said(text) => text,
        Fault::Pipe(PipeError::Refused(why)) => format!("The browser refused: {why}"),
        Fault::Pipe(PipeError::Crashed) => OUT_OF_MEMORY.into(),
        Fault::Pipe(PipeError::TooBig) => format!("The browser sent more than {} MB in one answer, so nothing was saved. Take a smaller size, or crop to an element.", pipe::MESSAGE_MAX >> 20),
        Fault::Pipe(PipeError::Closed) => match ended.code {
            // 128 + SIGKILL: what the kernel sends at the memory ceiling.
            Some(137) => OUT_OF_MEMORY.into(),
            Some(125) | None => format!("Docker is installed but does not answer: {}", ended.first),
            _ => format!("The browser stopped: {}", ended.last),
        },
    };
    ServiceError::Conflict(text)
}

/// Ends the container whatever happened in it, and puts what went wrong in one sentence.
pub async fn settle<T>(container: Container, done: Result<Result<T, Fault>, tokio::time::error::Elapsed>, limit: Duration, doing: &str) -> ServiceResult<T> {
    let ended = container.end().await;
    match done {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(fault)) => Err(explain(fault, &ended)),
        Err(_) => Err(ServiceError::Timeout(format!("Stopped after {} s, {doing}.", limit.as_secs()))),
    }
}

/// A call that failed still says what was refused: it is often why.
fn with_refused(error: ServiceError, refused: &Refused) -> ServiceError {
    let (names, _) = refused.names();
    if names.is_empty() {
        return error;
    }
    let also = format!(" Refused, outside this computer: {}.", names.join(", "));
    match error {
        ServiceError::Conflict(text) => ServiceError::Conflict(text + &also),
        ServiceError::Timeout(text) => ServiceError::Timeout(text + &also),
        other => other,
    }
}

pub struct Shot {
    pub path: String,
    pub size: Size,
    pub theme: Theme,
    /// The JPEG the agent looks at, in base64.
    pub seen: String,
}

pub struct Taken {
    pub shots: Vec<Shot>,
    pub before: Vec<String>,
    pub broke: Option<page::Broke>,
    pub report: page::Report,
}

/// The address the browser opens; a file of the topic is served for as long as the second value lives.
async fn reach(asked: &Page) -> ServiceResult<(String, Option<files::Served>)> {
    let failed = |e: std::io::Error| ServiceError::Internal(format!("serve the page: {e}"));
    match asked {
        Page::Address { url, .. } => Ok((url.clone(), None)),
        Page::File { folder, name } => {
            let served = files::serve(folder.clone()).await.map_err(failed)?;
            let mut url = reqwest::Url::parse(&format!("http://127.0.0.1:{}/", served.port)).map_err(|e| ServiceError::Internal(e.to_string()))?;
            if let Ok(mut path) = url.path_segments_mut() {
                path.pop_if_empty().push(name);
            }
            Ok((url.to_string(), Some(served)))
        }
    }
}

/// Saves the pictures, and finds the "before" of each "after".
async fn keep(state: &AppState, areas: &Areas, request: &Request, seen: page::Seen) -> ServiceResult<Taken> {
    let folder = save::folder(areas)?;
    let stamp = crate::db::item_wake::file_stamp(&state.pool).await?;
    let mut taken = Taken { shots: Vec::new(), before: Vec::new(), broke: seen.broke, report: seen.report };
    for frame in seen.frames {
        if request.when == Some(When::After) {
            taken.before.extend(save::latest_before(&folder, &request.name, &frame.size, frame.theme));
        }
        let path = save::write(&folder, &save::stem(&request.name, request.when, &frame.size, frame.theme), &stamp, &frame.png)?;
        taken.shots.push(Shot { path, size: frame.size, theme: frame.theme, seen: frame.seen });
    }
    Ok(taken)
}

pub async fn take(state: &AppState, areas: &Areas, request: Request) -> ServiceResult<Taken> {
    let until = Instant::now() + DEADLINE;
    let (program, image) = match image::ready(state).await {
        image::Ready::Yes { program, image } => (program, image),
        image::Ready::No { why } => return Err(ServiceError::Conflict(why)),
    };
    request.page.answers().await?;
    let late = |doing: &str| ServiceError::Timeout(format!("Stopped after {} s, {doing}.", DEADLINE.as_secs()));
    let _slot = timeout_at(until, state.capture.slots.acquire()).await.map_err(|_| late("while waiting for other captures"))?.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let (url, served) = reach(&request.page).await?;
    let launch = Launch { program, image, instance: container::instance(&state.config.db_path), profile: container::profile() };
    let mut container = Container::start(&launch).map_err(|e| ServiceError::Conflict(format!("Docker did not start: {e}")))?;
    let mut doing = String::new();
    let refused = container.guard.refused.clone();
    let done = timeout_at(until, page::take(&mut container.pipe, &url, &request, &mut doing)).await;
    let mut seen = settle(container, done, DEADLINE, &doing).await.map_err(|e| with_refused(e, &refused))?;
    let (blocked, more) = refused.names();
    seen.report.blocked = blocked;
    seen.report.cut |= more;
    if let Some(served) = &served {
        let origin = format!("http://127.0.0.1:{}", served.port);
        seen.report.address = seen.report.address.replacen(&origin, "", 1);
    }
    keep(state, areas, &request, seen).await
}
