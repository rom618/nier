//! What a call asks for, checked before anything starts.
use crate::error::{ServiceError, ServiceResult};
use crate::platform::dirs;
use crate::services::topic_files::{self, Areas, IN, OUT, TMP, WORK};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const NAME_MAX: usize = 40;
const STEPS_MAX: usize = 20;
pub const PICTURES_MAX: usize = 8;
const SIDE: std::ops::RangeInclusive<u32> = 200..=2560;
const CONNECT_WAIT: Duration = Duration::from_secs(2);
const ELSEWHERE: &str = "Only pages of this computer and files of the topic. Serve the page here first.";
pub const KEYS: [&str; 14] = ["Enter", "Escape", "Tab", "Space", "Backspace", "Delete", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"];

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// A page served on this computer: the whole address, its host and its port.
    Address { url: String, host: String, port: u16 },
    /// A file of the topic: the folder to serve and the file's name in it.
    File { folder: PathBuf, name: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    Before,
    After,
}

impl When {
    pub fn as_str(self) -> &'static str {
        match self {
            When::Before => "before",
            When::After => "after",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Size {
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub touch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }
}

/// A CSS selector, or `text=Save`.
#[derive(Clone, Debug, PartialEq)]
pub struct Target(pub String);

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Click(Target),
    Type(Target, String),
    Press(String),
    Scroll(Target),
    Wait(Target),
}

#[derive(Clone, Debug)]
pub struct Request {
    pub page: Page,
    pub name: String,
    pub when: Option<When>,
    pub sizes: Vec<Size>,
    pub themes: Vec<Theme>,
    pub steps: Vec<Step>,
    pub crop: Option<Target>,
}

fn bad(text: impl Into<String>) -> ServiceError {
    ServiceError::BadRequest(text.into())
}

/// An http(s) address of this computer: the only kind of page that is pictured.
pub fn local(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    matches!(url.scheme(), "http" | "https") && (matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.ends_with(".localhost"))
}

fn address(page: &str) -> ServiceResult<Page> {
    let url = reqwest::Url::parse(page).map_err(|_| bad(format!("`{page}` is not an address. Give one like http://localhost:5173/settings.")))?;
    if !local(&url) {
        return Err(bad(ELSEWHERE));
    }
    let host = url.host_str().unwrap_or("").to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    Ok(Page::Address { url: url.to_string(), host, port })
}

/// `in/…`, `out/…`, `work/…` or `tmp/…` of this topic, also when written as an absolute path.
fn relative(areas: &Areas, page: &str) -> Option<String> {
    let path = Path::new(page);
    if !path.is_absolute() {
        return Some(page.strip_prefix("./").unwrap_or(page).to_string());
    }
    let real = dirs::canonical(path).ok()?;
    [(IN, &areas.folder), (OUT, &areas.folder), (WORK, &areas.scratch), (TMP, &areas.scratch)].into_iter().find_map(|(head, base)| {
        let inside = dirs::canonical(&base.join(head)).ok()?;
        real.strip_prefix(inside).ok().map(|rest| format!("{head}/{}", dirs::slashed(rest)))
    })
}

fn hidden(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

fn file(areas: &Areas, page: &str) -> ServiceResult<Page> {
    let none = || bad(format!("No file `{page}` in this topic. Give a file of in/, out/, work/ or tmp/, or an address like http://localhost:5173."));
    let rel = relative(areas, page).ok_or_else(none)?;
    let head = rel.split('/').next().unwrap_or("");
    if ![IN, OUT, WORK, TMP].contains(&head) || hidden(Path::new(&rel)) {
        return Err(none());
    }
    let real = topic_files::resolve(areas, &rel).map_err(|_| none())?;
    let base = if head == IN || head == OUT { &areas.folder } else { &areas.scratch };
    let inside = dirs::canonical(base).ok().and_then(|b| real.strip_prefix(b).ok().map(Path::to_path_buf)).ok_or_else(none)?;
    match (real.parent(), real.file_name()) {
        (Some(folder), Some(name)) if real.is_file() && !hidden(&inside) => Ok(Page::File { folder: folder.to_path_buf(), name: name.to_string_lossy().into_owned() }),
        _ => Err(none()),
    }
}

impl Page {
    /// Whether something listens there; a file needs no server of the agent's.
    pub async fn answers(&self) -> ServiceResult<()> {
        let Page::Address { host, port, .. } = self else { return Ok(()) };
        let tries: &[&str] = match host.as_str() {
            "127.0.0.1" => &["127.0.0.1"],
            "[::1]" => &["::1"],
            _ => &["127.0.0.1", "::1"],
        };
        for ip in tries {
            if let Ok(Ok(_)) = tokio::time::timeout(CONNECT_WAIT, tokio::net::TcpStream::connect((*ip, *port))).await {
                return Ok(());
            }
        }
        Err(ServiceError::Conflict(format!("Nothing answers at {host}:{port}. Start the server, then call again.")))
    }
}

fn size(text: &str) -> ServiceResult<Size> {
    let of = |width, height, scale, touch| Size { label: text.to_string(), width, height, scale, touch };
    match text {
        "desktop" => Ok(of(1440, 900, 1, false)),
        "phone" => Ok(of(393, 852, 2, true)),
        _ => text
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .filter(|(w, h)| SIDE.contains(w) && SIDE.contains(h))
            .map(|(w, h)| of(w, h, 1, false))
            .ok_or_else(|| bad(format!("`{text}` is not a size: desktop, phone, or WIDTHxHEIGHT from 200 to 2560 each way."))),
    }
}

fn theme(text: &str) -> ServiceResult<Theme> {
    match text {
        "light" => Ok(Theme::Light),
        "dark" => Ok(Theme::Dark),
        _ => Err(bad(format!("`{text}` is not a theme: light or dark."))),
    }
}

/// The texts of a list, each kept once; the default when it is absent or empty.
fn words(body: &Value, field: &str, default: &str) -> ServiceResult<Vec<String>> {
    let wrong = || bad(format!("`{field}` is a list of texts."));
    let list = match &body[field] {
        Value::Null => Vec::new(),
        Value::Array(list) => list.clone(),
        _ => return Err(wrong()),
    };
    let mut out: Vec<String> = Vec::new();
    for item in list {
        let text = item.as_str().ok_or_else(wrong)?.to_string();
        if !out.contains(&text) {
            out.push(text);
        }
    }
    if out.is_empty() {
        out.push(default.to_string());
    }
    Ok(out)
}

fn target(value: &Value) -> Option<Target> {
    value.as_str().filter(|s| !s.trim().is_empty()).map(|s| Target(s.to_string()))
}

fn step(number: usize, value: &Value) -> ServiceResult<Step> {
    let wrong = || bad(format!("Step {number}: one of {{\"click\": …}}, {{\"type\": …, \"text\": …}}, {{\"press\": …}}, {{\"scroll\": …}} or {{\"wait\": …}}."));
    let object = value.as_object().ok_or_else(wrong)?;
    let kinds: Vec<&str> = object.keys().map(String::as_str).filter(|k| *k != "text").collect();
    let [kind] = kinds[..] else { return Err(wrong()) };
    if kind == "press" {
        let key = object["press"].as_str().filter(|k| KEYS.contains(k) || k.chars().count() == 1).ok_or_else(|| bad(format!("Step {number}: press one of {}, or one character.", KEYS.join(", "))))?;
        return Ok(Step::Press(key.to_string()));
    }
    let on = target(&object[kind]).ok_or_else(wrong)?;
    match kind {
        "click" => Ok(Step::Click(on)),
        "scroll" => Ok(Step::Scroll(on)),
        "wait" => Ok(Step::Wait(on)),
        "type" => Ok(Step::Type(on, object.get("text").and_then(Value::as_str).ok_or_else(wrong)?.to_string())),
        _ => Err(wrong()),
    }
}

pub fn parse(body: &Value, areas: &Areas) -> ServiceResult<Request> {
    let page = body["page"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| bad("`page` is required: an address of this computer or a file of the topic."))?;
    let name = body["name"].as_str().unwrap_or("");
    if name.is_empty() || name.len() > NAME_MAX || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(bad("`name` is required: letters, digits and -, 40 characters at most."));
    }
    let when = match &body["when"] {
        Value::Null => None,
        v if v == "before" => Some(When::Before),
        v if v == "after" => Some(When::After),
        _ => return Err(bad("`when` is \"before\" or \"after\".")),
    };
    let sizes = words(body, "sizes", "desktop")?.iter().map(|s| size(s)).collect::<ServiceResult<Vec<_>>>()?;
    let themes = words(body, "themes", "light")?.iter().map(|t| theme(t)).collect::<ServiceResult<Vec<_>>>()?;
    if sizes.len() * themes.len() > PICTURES_MAX {
        return Err(bad(format!("{} pictures asked, {PICTURES_MAX} at most in one call. Call again for the others.", sizes.len() * themes.len())));
    }
    let steps = match &body["steps"] {
        Value::Null => Vec::new(),
        Value::Array(list) if list.len() <= STEPS_MAX => list.iter().enumerate().map(|(i, v)| step(i + 1, v)).collect::<ServiceResult<Vec<_>>>()?,
        _ => return Err(bad(format!("`steps` is a list of {STEPS_MAX} at most."))),
    };
    let crop = match &body["crop"] {
        Value::Null => None,
        v => Some(target(v).ok_or_else(|| bad("`crop` is a CSS selector or text=…."))?),
    };
    let page = if page.contains("://") { address(page)? } else { file(areas, page)? };
    Ok(Request { page, name: name.to_string(), when, sizes, themes, steps, crop })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Topic {
        dir: tempfile::TempDir,
        areas: Areas,
    }

    fn topic() -> Topic {
        let dir = tempfile::tempdir().unwrap();
        let areas = Areas::new(dir.path().join("topic"), dir.path().join("scratch"));
        topic_files::ensure_layout(&areas).unwrap();
        std::fs::create_dir_all(areas.scratch.join("work/site")).unwrap();
        std::fs::write(areas.scratch.join("work/site/index.html"), "<p>hello").unwrap();
        std::fs::write(areas.scratch.join("work/site/.env"), "A=1").unwrap();
        Topic { dir, areas }
    }

    fn asked(topic: &Topic, page: &str) -> ServiceResult<Request> {
        parse(&json!({"page": page, "name": "save-button"}), &topic.areas)
    }

    #[test]
    fn a_page_alone_gives_one_light_desktop_picture() {
        let request = asked(&topic(), "http://localhost:5173/settings").unwrap();
        assert_eq!(request.page, Page::Address { url: "http://localhost:5173/settings".into(), host: "localhost".into(), port: 5173 });
        assert_eq!(request.sizes, vec![Size { label: "desktop".into(), width: 1440, height: 900, scale: 1, touch: false }]);
        assert_eq!((request.themes, request.when, request.crop), (vec![Theme::Light], None, None));
    }

    #[test]
    fn only_pages_of_this_computer_are_accepted() {
        let topic = topic();
        for page in ["http://app.localhost:80", "https://127.0.0.1:8443/a", "http://[::1]:3000"] {
            assert!(asked(&topic, page).is_ok(), "{page}");
        }
        for page in ["https://example.org", "http://localhost@example.org", "http://localhost.example.org", "http://192.0.2.2", "file:///etc/hosts", "ftp://localhost/a"] {
            assert_eq!(asked(&topic, page).unwrap_err().to_string(), ELSEWHERE, "{page}");
        }
    }

    #[test]
    fn a_file_of_the_topic_is_served_from_its_folder_and_nothing_else_is() {
        let topic = topic();
        let folder = dirs::canonical(&topic.areas.scratch.join("work/site")).unwrap();
        let expected = Page::File { folder, name: "index.html".into() };
        assert_eq!(asked(&topic, "work/site/index.html").unwrap().page, expected);
        assert_eq!(asked(&topic, &topic.areas.scratch.join("work/site/index.html").to_string_lossy()).unwrap().page, expected);
        let outside = topic.dir.path().join("secret.html");
        std::fs::write(&outside, "x").unwrap();
        std::fs::write(topic.areas.folder.join("pending/a.html"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, topic.areas.scratch.join("work/site/link.html")).unwrap();
        let other = topic.dir.path().join("other/work/site/index.html");
        for page in ["work/../../secret.html", "work/site/link.html", "work/site/.env", "pending/a.html", "work/site", "nope.html", &outside.to_string_lossy(), &other.to_string_lossy()] {
            assert!(asked(&topic, page).unwrap_err().to_string().starts_with("No file"), "{page}");
        }
    }

    #[test]
    fn sizes_themes_and_steps_are_read_and_bounded() {
        let topic = topic();
        let ask = |extra: Value| {
            let mut body = json!({"page": "http://localhost:1", "name": "a"});
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            parse(&body, &topic.areas)
        };
        let full = ask(json!({"when": "after", "sizes": ["desktop", "phone", "1024x768"], "themes": ["light", "dark"], "crop": "#toolbar",
            "steps": [{"click": "#menu"}, {"type": "#name", "text": "Garden"}, {"press": "Escape"}, {"scroll": "#footer"}, {"wait": ".saved"}]})).unwrap();
        assert_eq!(full.sizes.iter().map(|s| (s.width, s.height, s.scale, s.touch)).collect::<Vec<_>>(), vec![(1440, 900, 1, false), (393, 852, 2, true), (1024, 768, 1, false)]);
        assert_eq!(full.steps[1], Step::Type(Target("#name".into()), "Garden".into()));
        assert_eq!((full.when, full.steps.len()), (Some(When::After), 5));
        for wrong in [json!({"name": "a b"}), json!({"name": "x".repeat(41)}), json!({"when": "later"}), json!({"sizes": ["100x100"]}), json!({"themes": ["blue"]}),
            json!({"steps": [{"hover": "#a"}]}), json!({"steps": [{"press": "Ctrl+K"}]}), json!({"steps": [{"type": "#a"}]}), json!({"steps": vec![json!({"wait": "a"}); 21]}),
            json!({"sizes": ["desktop", "phone", "300x300", "400x400", "500x500"], "themes": ["light", "dark"]})] {
            assert!(ask(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[tokio::test]
    async fn a_server_that_is_not_there_is_said_before_anything_starts() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let page = Page::Address { url: String::new(), host: "localhost".into(), port };
        page.answers().await.unwrap();
        drop(listener);
        assert_eq!(page.answers().await.unwrap_err().to_string(), format!("Nothing answers at localhost:{port}. Start the server, then call again."));
    }
}
