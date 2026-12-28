//! Loads the page in each size and theme, runs the steps and takes the pictures.
use super::Fault;
use super::pipe::{Pipe, PipeError};
use super::request::{self, Request, Size, Step, Target, Theme};
use crate::util::text::clip_chars;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

const QUIET: Duration = Duration::from_millis(500);
const QUIET_LIMIT: Duration = Duration::from_secs(5);
const STEP_LIMIT: Duration = Duration::from_secs(5);
const AGAIN: Duration = Duration::from_millis(100);
const MARGIN: f64 = 16.0;
const LINE_MAX: usize = 200;
const NOTED_MAX: usize = 50;

/// Finds the one visible element a selector or `text=…` names, and brings it into view.
const FIND: &str = r#"(selector, focus) => {
  const clean = s => (s || '').replace(/\s+/g, ' ').trim();
  let found;
  if (selector.startsWith('text=')) {
    const want = clean(selector.slice(5));
    const says = e => clean(e.matches('input[type=button],input[type=submit]') ? e.value : e.textContent) === want;
    found = [...document.querySelectorAll('body, body *')].filter(e => says(e) && ![...e.children].some(says));
  } else {
    try { found = [...document.querySelectorAll(selector)]; } catch { return { invalid: true }; }
  }
  found = found.filter(e => e.checkVisibility({ visibilityProperty: true }) && e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().height > 0);
  if (found.length !== 1) return { count: found.length };
  const element = found[0];
  element.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
  if (focus) {
    element.focus();
    try { element.setSelectionRange(element.value.length, element.value.length); } catch {}
  }
  const r = element.getBoundingClientRect();
  const view = window.visualViewport;
  return {
    count: 1, focused: element.contains(document.activeElement),
    x: (r.x + r.width / 2 - view.offsetLeft) * view.scale, y: (r.y + r.height / 2 - view.offsetTop) * view.scale,
    left: r.x + window.scrollX, top: r.y + window.scrollY, width: r.width, height: r.height,
  };
}"#;

pub struct Frame {
    pub size: Size,
    pub theme: Theme,
    pub png: Vec<u8>,
    /// The JPEG at scale 1 the agent looks at, in base64 as the browser gives it.
    pub seen: String,
}

#[derive(Default)]
pub struct Report {
    pub address: String,
    pub browser: String,
    pub errors: Vec<String>,
    pub failed: Vec<String>,
    pub dialogs: Vec<String>,
    /// The network never stayed quiet: the picture was taken anyway.
    pub busy: bool,
    /// Addresses outside this computer that the browser was refused.
    pub blocked: Vec<String>,
    /// Some list was too long to be kept whole.
    pub cut: bool,
}

/// A step or the crop that could not be done, with the page at that moment.
pub struct Broke {
    pub text: String,
    pub seen: String,
}

#[derive(Default)]
pub struct Seen {
    pub frames: Vec<Frame>,
    pub broke: Option<Broke>,
    pub report: Report,
}

pub fn decode(data: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for byte in data.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        held = (held << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out
}

fn short(text: &str) -> String {
    clip_chars(text.lines().next().unwrap_or(""), LINE_MAX)
}

fn once(list: &mut Vec<String>, cut: &mut bool, text: String) {
    if list.contains(&text) {
        return;
    }
    if list.len() < NOTED_MAX {
        list.push(text);
    } else {
        *cut = true;
    }
}

fn key_of(key: &str) -> (String, String, u32, String) {
    let named = [("Enter", 13, "\r"), ("Escape", 27, ""), ("Tab", 9, ""), ("Space", 32, " "), ("Backspace", 8, ""), ("Delete", 46, ""), ("ArrowUp", 38, ""), ("ArrowDown", 40, ""), ("ArrowLeft", 37, ""), ("ArrowRight", 39, ""), ("Home", 36, ""), ("End", 35, ""), ("PageUp", 33, ""), ("PageDown", 34, "")];
    match named.iter().find(|(name, _, _)| *name == key) {
        Some((name, code, text)) => {
            let typed = if *name == "Space" { " " } else { name };
            (typed.to_string(), name.to_string(), *code, text.to_string())
        }
        None => {
            let code = key.chars().next().filter(char::is_ascii_alphanumeric).map_or(0, |c| c.to_ascii_uppercase() as u32);
            (key.to_string(), String::new(), code, key.to_string())
        }
    }
}

struct Tab<'a> {
    pipe: &'a mut Pipe,
    report: &'a mut Report,
    origin: &'a str,
    session: String,
    pending: HashSet<String>,
    moved: Instant,
    loaded: bool,
}

impl Tab<'_> {
    fn path(&self, url: &str) -> String {
        short(url.strip_prefix(self.origin).filter(|rest| rest.starts_with('/')).unwrap_or(url))
    }

    fn note_network(&mut self, method: &str, params: &Value) {
        let id = params["requestId"].as_str().unwrap_or("").to_string();
        self.moved = Instant::now();
        match method {
            "Network.requestWillBeSent" => {
                self.pending.insert(id);
            }
            "Network.responseReceived" => {
                // A live stream stays open for ever: once answered, only the data it sends keeps the page busy.
                self.pending.remove(&id);
                let status = params["response"]["status"].as_i64().unwrap_or(0);
                if status >= 400 {
                    let text = format!("{} ({status})", self.path(params["response"]["url"].as_str().unwrap_or("")));
                    once(&mut self.report.failed, &mut self.report.cut, text);
                }
            }
            "Network.loadingFinished" => {
                self.pending.remove(&id);
            }
            "Network.loadingFailed" => {
                self.pending.remove(&id);
                if params["canceled"] != true {
                    let why = params["errorText"].as_str().unwrap_or("failed");
                    once(&mut self.report.failed, &mut self.report.cut, format!("a {} ({why})", params["type"].as_str().unwrap_or("request").to_lowercase()));
                }
            }
            _ => {}
        }
    }

    fn note(&mut self, event: Value) {
        if event["sessionId"] != self.session.as_str() {
            return;
        }
        let params = &event["params"];
        match event["method"].as_str().unwrap_or("") {
            method if method.starts_with("Network.") => self.note_network(method, params),
            "Page.loadEventFired" => self.loaded = true,
            "Page.javascriptDialogOpening" => once(&mut self.report.dialogs, &mut self.report.cut, format!("{} \"{}\"", params["type"].as_str().unwrap_or("dialog"), short(params["message"].as_str().unwrap_or("")))),
            "Runtime.exceptionThrown" => {
                let thrown = &params["exceptionDetails"];
                once(&mut self.report.errors, &mut self.report.cut, short(thrown["exception"]["description"].as_str().or(thrown["text"].as_str()).unwrap_or("")));
            }
            "Runtime.consoleAPICalled" if params["type"] == "error" => {
                let words: Vec<String> = params["args"].as_array().into_iter().flatten().map(|a| a["value"].as_str().or(a["description"].as_str()).map_or_else(|| a["value"].to_string(), str::to_string)).collect();
                once(&mut self.report.errors, &mut self.report.cut, short(&words.join(" ")));
            }
            _ => {}
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, PipeError> {
        let answer = self.pipe.call(Some(&self.session), method, params).await;
        while let Some(event) = self.pipe.queued() {
            self.note(event);
        }
        answer
    }

    async fn evaluate(&mut self, expression: String) -> Result<Value, PipeError> {
        let mut answer = self.call("Runtime.evaluate", json!({"expression": expression, "awaitPromise": true, "returnByValue": true})).await?;
        Ok(answer["result"]["value"].take())
    }

    async fn open(&mut self, size: &Size, theme: Theme, url: &str) -> Result<(), Fault> {
        for domain in ["Page.enable", "Runtime.enable", "Network.enable", "Inspector.enable"] {
            self.call(domain, json!({})).await?;
        }
        self.call("Emulation.setDeviceMetricsOverride", json!({"width": size.width, "height": size.height, "deviceScaleFactor": size.scale, "mobile": size.touch})).await?;
        self.call("Emulation.setTouchEmulationEnabled", json!({"enabled": size.touch})).await?;
        self.call("Emulation.setEmulatedMedia", json!({"features": [{"name": "prefers-color-scheme", "value": theme.as_str()}]})).await?;
        let gone = self.call("Page.navigate", json!({"url": url})).await?;
        match gone["errorText"].as_str().filter(|e| !e.is_empty()) {
            None => Ok(()),
            Some("net::ERR_CONNECTION_REFUSED") => Err(Fault::Said(format!("Nothing answers at {}. Start the server, then call again.", self.origin))),
            Some("net::ERR_UNSAFE_PORT") => Err(Fault::Said("The browser refuses that port. Serve the page on another port.".into())),
            Some(why) => Err(Fault::Said(format!("The page did not load: {why}."))),
        }
    }

    /// Page loaded, fonts ready, network quiet for 0.5 s (5 s at most).
    async fn settle(&mut self) -> Result<(), PipeError> {
        while !self.loaded {
            let event = self.pipe.event().await?;
            self.note(event);
        }
        self.evaluate("document.fonts.ready.then(() => true)".into()).await?;
        let until = Instant::now() + QUIET_LIMIT;
        self.moved = Instant::now();
        loop {
            let end = if self.pending.is_empty() { (self.moved + QUIET).min(until) } else { until };
            match timeout_at(end, self.pipe.event()).await {
                Ok(event) => self.note(event?),
                Err(_) => break,
            }
            if Instant::now() >= until {
                break;
            }
        }
        self.report.busy |= Instant::now() >= until;
        Ok(())
    }

    /// Waits up to 5 s for the target to name exactly one visible element.
    async fn find(&mut self, target: &Target, focus: bool) -> Result<Result<Value, String>, PipeError> {
        let expression = format!("({FIND})({}, {focus})", json!(target.0));
        let until = Instant::now() + STEP_LIMIT;
        loop {
            let found = match self.evaluate(expression.clone()).await {
                Ok(found) => found,
                // The page is changing under the question: ask again.
                Err(PipeError::Refused(_)) => Value::Null,
                Err(e) => return Err(e),
            };
            if found["invalid"] == true {
                return Ok(Err(format!("`{}` is not a CSS selector.", target.0)));
            }
            if found["count"] == 1 {
                return Ok(Ok(found));
            }
            if Instant::now() >= until {
                return Ok(Err(match found["count"].as_i64().unwrap_or(0) {
                    0 => format!("nothing matches `{}` after {} s.", target.0, STEP_LIMIT.as_secs()),
                    n => format!("{n} elements match `{}`. Give a more precise one.", target.0),
                }));
            }
            tokio::time::sleep(AGAIN).await;
        }
    }

    async fn click(&mut self, x: &Value, y: &Value) -> Result<(), PipeError> {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1})).await?;
        }
        Ok(())
    }

    async fn press(&mut self, name: &str) -> Result<(), PipeError> {
        let (key, code, number, text) = key_of(name);
        let down = if text.is_empty() { "rawKeyDown" } else { "keyDown" };
        self.call("Input.dispatchKeyEvent", json!({"type": down, "key": key, "code": code, "windowsVirtualKeyCode": number, "text": text})).await?;
        self.call("Input.dispatchKeyEvent", json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": number})).await?;
        Ok(())
    }

    async fn step(&mut self, step: &Step) -> Result<Result<(), String>, PipeError> {
        let (target, focus) = match step {
            Step::Press(key) => return self.press(key).await.map(Ok),
            Step::Type(target, _) => (target, true),
            Step::Click(target) | Step::Scroll(target) | Step::Wait(target) => (target, false),
        };
        let found = match self.find(target, focus).await? {
            Ok(found) => found,
            Err(why) => return Ok(Err(why)),
        };
        match step {
            Step::Click(_) => self.click(&found["x"], &found["y"]).await?,
            Step::Type(_, _) if found["focused"] != true => return Ok(Err(format!("`{}` cannot take text.", target.0))),
            Step::Type(_, text) => {
                self.call("Input.insertText", json!({"text": text})).await?;
            }
            _ => {}
        }
        Ok(Ok(()))
    }

    async fn drawn(&mut self) -> Result<(), PipeError> {
        self.evaluate("new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))".into()).await.map(drop)
    }

    /// The part of the page to take when it is not simply the window.
    async fn area(&mut self, crop: Option<&Target>) -> Result<Result<Option<Value>, String>, PipeError> {
        let Some(target) = crop else { return Ok(Ok(None)) };
        let found = match self.find(target, false).await? {
            Ok(found) => found,
            Err(why) => return Ok(Err(format!("Crop: {why}"))),
        };
        self.drawn().await?;
        let of = |field: &str| found[field].as_f64().unwrap_or(0.0);
        let page = self.call("Page.getLayoutMetrics", json!({})).await?["cssContentSize"].take();
        let (x, y) = ((of("left") - MARGIN).max(0.0), (of("top") - MARGIN).max(0.0));
        let right = (of("left") + of("width") + MARGIN).min(page["width"].as_f64().unwrap_or(f64::MAX));
        let bottom = (of("top") + of("height") + MARGIN).min(page["height"].as_f64().unwrap_or(f64::MAX));
        Ok(Ok(Some(json!({"x": x, "y": y, "width": right - x, "height": bottom - y, "scale": 1}))))
    }

    async fn shot(&mut self, mut params: Value) -> Result<String, PipeError> {
        let mut answer = self.call("Page.captureScreenshot", params.take()).await?;
        Ok(answer["data"].take().as_str().unwrap_or("").to_string())
    }

    /// The JPEG at scale 1, taken by the browser itself.
    async fn small(&mut self, size: &Size, area: Option<&Value>) -> Result<String, PipeError> {
        let mut params = json!({"format": "jpeg", "quality": 85});
        let mut clip = area.cloned();
        if clip.is_none() && size.scale > 1 {
            let view = self.call("Page.getLayoutMetrics", json!({})).await?["cssVisualViewport"].take();
            clip = Some(json!({"x": view["pageX"], "y": view["pageY"], "width": view["clientWidth"], "height": view["clientHeight"]}));
        }
        if let Some(mut clip) = clip {
            clip["scale"] = json!(1.0 / f64::from(size.scale));
            params["clip"] = clip;
            params["captureBeyondViewport"] = json!(area.is_some());
        }
        self.shot(params).await
    }

    /// The steps then the picture; `Some` is the sentence of the step that could not be done.
    async fn picture(&mut self, request: &Request, size: &Size, theme: Theme, frames: &mut Vec<Frame>, doing: &mut String) -> Result<Option<String>, PipeError> {
        for (index, step) in request.steps.iter().enumerate() {
            *doing = format!("during step {}", index + 1);
            if let Err(why) = self.step(step).await? {
                return Ok(Some(format!("Step {}: {why}", index + 1)));
            }
        }
        *doing = "while taking the picture".into();
        let area = match self.area(request.crop.as_ref()).await? {
            Ok(area) => area,
            Err(why) => return Ok(Some(why)),
        };
        self.drawn().await?;
        let mut params = json!({"format": "png"});
        if let Some(area) = &area {
            params["clip"] = area.clone();
            params["captureBeyondViewport"] = json!(true);
        }
        let png = decode(&self.shot(params).await?);
        let seen = self.small(size, area.as_ref()).await?;
        frames.push(Frame { size: size.clone(), theme, png, seen });
        Ok(None)
    }
}

fn still_here(address: &str) -> Result<(), Fault> {
    if reqwest::Url::parse(address).is_ok_and(|url| request::local(&url)) {
        return Ok(());
    }
    let why = if address.starts_with("chrome-error:") {
        "The page ended on the browser's error page: something it went to did not load, so nothing was saved.".to_string()
    } else {
        format!("The page left this computer: it ended at {}. Only pages of this computer are pictured, so nothing was saved.", short(address))
    };
    Err(Fault::Said(why))
}

/// A tab of its own for each size and theme: nothing a step stored stays for the next.
async fn one(pipe: &mut Pipe, url: &str, request: &Request, size: &Size, theme: Theme, seen: &mut Seen, doing: &mut String) -> Result<(), Fault> {
    let context = pipe.call(None, "Target.createBrowserContext", json!({})).await?["browserContextId"].take();
    let target = pipe.call(None, "Target.createTarget", json!({"url": "about:blank", "browserContextId": context})).await?["targetId"].take();
    let session = pipe.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true})).await?["sessionId"].take();
    let origin = reqwest::Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
    let session = session.as_str().unwrap_or("").to_string();
    let mut tab = Tab { pipe, report: &mut seen.report, origin: &origin, session, pending: HashSet::new(), moved: Instant::now(), loaded: false };
    *doing = "while loading the page".into();
    tab.open(size, theme, url).await?;
    tab.settle().await?;
    let broke = tab.picture(request, size, theme, &mut seen.frames, doing).await?;
    let address = tab.evaluate("location.href".into()).await?;
    tab.report.address = address.as_str().unwrap_or("").to_string();
    still_here(&tab.report.address)?;
    if let Some(text) = broke {
        let now = tab.small(size, None).await?;
        seen.broke = Some(Broke { text, seen: now });
    }
    pipe.call(None, "Target.disposeBrowserContext", json!({"browserContextId": context})).await?;
    Ok(())
}

/// `doing` says where the work is, for the sentence of a call that runs out of time.
pub async fn take(pipe: &mut Pipe, url: &str, request: &Request, doing: &mut String) -> Result<Seen, Fault> {
    let mut seen = Seen::default();
    *doing = "while starting the browser".into();
    let product = pipe.call(None, "Browser.getVersion", json!({})).await?["product"].take();
    let version = product.as_str().and_then(|p| p.split('/').nth(1)).and_then(|v| v.split('.').next()).unwrap_or("");
    seen.report.browser = format!("Chromium {version}");
    for size in &request.sizes {
        for theme in &request.themes {
            if seen.broke.is_none() {
                one(pipe, url, request, size, *theme, &mut seen, doing).await?;
            }
        }
    }
    seen.report.cut |= pipe.cut;
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pictures_are_decoded() {
        assert_eq!(decode("aGVsbG8="), b"hello");
        assert_eq!(decode("iVBORw0KGgo="), b"\x89PNG\r\n\x1a\n");
        assert_eq!(decode(""), b"");
    }

    #[test]
    fn keys_are_named_as_the_browser_expects_them() {
        assert_eq!(key_of("Enter"), ("Enter".into(), "Enter".into(), 13, "\r".into()));
        assert_eq!(key_of("Space"), (" ".into(), "Space".into(), 32, " ".into()));
        assert_eq!(key_of("a"), ("a".into(), String::new(), 65, "a".into()));
        assert_eq!(short(&format!("{}\nmore", "é".repeat(300))), format!("{}...", "é".repeat(LINE_MAX)));
    }
}
