#![cfg(unix)]
mod common;
use axum::body::{Body, Bytes};
use axum::response::Html;
use axum::routing::get;
use common::capture::{launch, none_left};
use nier::services::capture::container::{Container, Launch};
use nier::services::capture::page::{Seen, take};
use nier::services::capture::request::{Request, parse};
use nier::services::capture::settle;
use nier::services::topic_files::Areas;
use serde_json::{Value, json};
use std::time::Duration;

const PAGE: &str = r##"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<style>body{margin:0;padding:20px;background:#fff;color:#111;font:20px sans-serif} @media (prefers-color-scheme: dark){body{background:#101010;color:#eee}}
#box{width:100px;height:50px;margin:40px;background:#c33}</style></head><body>
<h1>Jardin à côté, été — 花园测试 🌱🌻</h1>
<div id="box"></div>
<button id="menu">Menu</button>
<div id="panel" hidden><input id="name" value="My "></div>
<button class="row">One</button><button class="row"><span>Two</span></button><button class="row">Three</button>
<span id="ghost" style="display:none">ghost</span>
<div style="height:2000px"></div><footer id="footer">The end</footer>
<script>
console.error('theme dark=' + matchMedia('(prefers-color-scheme: dark)').matches + ' ' + getComputedStyle(document.body).backgroundColor);
menu.onclick = () => { panel.hidden = false; setTimeout(() => { const d = document.createElement('p'); d.className = 'saved'; d.textContent = 'Saved'; panel.append(d); }, 2000); };
document.querySelectorAll('.row')[1].onclick = () => console.error('two clicked');
onkeydown = e => console.error('key ' + e.key + ', name is ' + document.querySelector('#name').value);
</script></body></html>"##;

const BUSY: &str = r#"<!doctype html><p>never quiet</p><script>alert('Saved "it"'); setInterval(() => fetch('/missing'), 100); nothing.here();</script>"#;

const LIVE: &str = "<!doctype html><p>live</p><script>fetch('/stream').then(r => r.body.getReader().read());</script>";

/// One line, then nothing, and never the end.
async fn stream() -> Body {
    let first = futures_util::stream::once(async { Ok::<_, std::io::Error>(Bytes::from("data: one\n\n")) });
    Body::from_stream(futures_util::StreamExt::chain(first, futures_util::stream::pending()))
}

/// The test page and the others, on one address only.
async fn served(ip: &str) -> String {
    let router = axum::Router::new().route("/", get(|| async { Html(PAGE) })).route("/busy", get(|| async { Html(BUSY) }))
        .route("/live", get(|| async { Html(LIVE) }))
        .route("/stream", get(stream));
    let listener = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}/")
}

fn request(url: &str, extra: Value) -> Request {
    let mut body = json!({"page": url, "name": "test"});
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    parse(&body, &Areas::new("/nowhere", "/nowhere")).unwrap()
}

async fn taken(launch: &Launch, request: &Request, url: &str) -> Seen {
    let mut container = Container::start(launch).unwrap();
    let limit = Duration::from_secs(45);
    let mut doing = String::new();
    let done = tokio::time::timeout(limit, take(&mut container.pipe, url, request, &mut doing)).await;
    settle(container, done, limit, &doing).await.unwrap()
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..4], b"\x89PNG");
    (u32::from_be_bytes(bytes[16..20].try_into().unwrap()), u32::from_be_bytes(bytes[20..24].try_into().unwrap()))
}

fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    let mut at = 2;
    while at + 9 < bytes.len() {
        let (marker, length) = (bytes[at + 1], usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]])));
        if matches!(marker, 0xc0..=0xc2) {
            let of = |i: usize| u32::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            return (of(at + 7), of(at + 5));
        }
        at += 2 + length;
    }
    panic!("no size in this JPEG");
}

/// Kept in the build folder, to be looked at.
fn keep(name: &str, png: &[u8]) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("captures");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), png).unwrap();
}

#[tokio::test]
async fn each_size_and_theme_has_its_dimensions_and_the_page_sees_the_theme() {
    let Some(launch) = launch("sizes") else { return };
    let url = served("127.0.0.1").await;
    let seen = taken(&launch, &request(&url, json!({"sizes": ["desktop", "phone"], "themes": ["light", "dark"]})), &url).await;
    let sizes: Vec<_> = seen.frames.iter().map(|f| (f.size.label.as_str(), f.theme.as_str(), png_size(&f.png), jpeg_size(&nier::services::capture::page::decode(&f.seen)))).collect();
    assert_eq!(sizes, vec![
        ("desktop", "light", (1440, 900), (1440, 900)),
        ("desktop", "dark", (1440, 900), (1440, 900)),
        ("phone", "light", (786, 1704), (393, 852)),
        ("phone", "dark", (786, 1704), (393, 852)),
    ]);
    assert_eq!(seen.report.errors, ["theme dark=false rgb(255, 255, 255)", "theme dark=true rgb(16, 16, 16)"]);
    assert!(seen.report.browser.starts_with("Chromium 1") && seen.report.address == url && !seen.report.busy, "{}", seen.report.browser);
    for frame in &seen.frames {
        keep(&format!("page-{}-{}.png", frame.size.label, frame.theme.as_str()), &frame.png);
    }
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn steps_run_in_order_and_a_crop_takes_the_element_with_its_margin() {
    let Some(launch) = launch("steps") else { return };
    let url = served("::1").await;
    let steps = json!([{"click": "text=Menu"}, {"type": "#name", "text": "Garden"}, {"press": "Escape"}, {"click": "text=Two"}, {"wait": ".saved"}, {"scroll": "#footer"}]);
    let seen = taken(&launch, &request(&url, json!({"steps": steps, "crop": "#box", "sizes": ["desktop", "phone"]})), &url).await;
    assert!(seen.broke.is_none(), "{:?}", seen.broke.map(|b| b.text));
    assert_eq!(seen.report.errors[1..], ["key Escape, name is My Garden", "two clicked"]);
    let sizes: Vec<_> = seen.frames.iter().map(|f| (png_size(&f.png), jpeg_size(&nier::services::capture::page::decode(&f.seen)))).collect();
    assert_eq!(sizes, vec![((132, 82), (132, 82)), ((264, 164), (132, 82))]);
    keep("crop-box.png", &seen.frames[0].png);
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn a_step_that_cannot_be_done_is_told_with_the_page_at_that_moment() {
    let url = served("127.0.0.1").await;
    for (step, expected) in [
        ("#save", "Step 1: nothing matches `#save` after 5 s."),
        ("#ghost", "Step 1: nothing matches `#ghost` after 5 s."),
        ("button.row", "Step 1: 3 elements match `button.row`. Give a more precise one."),
        ("button[", "Step 1: `button[` is not a CSS selector."),
    ] {
        let Some(launch) = launch("broke") else { return };
        let seen = taken(&launch, &request(&url, json!({"steps": [{"click": step}], "themes": ["light", "dark"]})), &url).await;
        let broke = seen.broke.unwrap();
        assert_eq!(broke.text, expected);
        assert!(seen.frames.is_empty() && jpeg_size(&nier::services::capture::page::decode(&broke.seen)) == (1440, 900));
        none_left(&launch.instance).await;
    }
}

#[tokio::test]
async fn a_busy_page_with_an_alert_and_errors_is_still_taken_and_told() {
    let Some(launch) = launch("busy") else { return };
    let url = format!("{}busy", served("127.0.0.1").await);
    let seen = taken(&launch, &request(&url, json!({})), &url).await;
    assert_eq!(seen.frames.len(), 1);
    assert!(seen.report.busy);
    assert_eq!(seen.report.dialogs, ["alert \"Saved \"it\"\""]);
    assert!(seen.report.errors.iter().any(|e| e.contains("nothing is not defined")), "{:?}", seen.report.errors);
    assert!(seen.report.failed.contains(&"/missing (404)".to_string()), "{:?}", seen.report.failed);
    none_left(&launch.instance).await;
}

#[tokio::test]
async fn an_open_stream_that_sends_nothing_does_not_make_the_page_busy() {
    let Some(launch) = launch("live") else { return };
    let url = format!("{}live", served("127.0.0.1").await);
    let seen = taken(&launch, &request(&url, json!({})), &url).await;
    assert!(seen.frames.len() == 1 && !seen.report.busy);
    none_left(&launch.instance).await;
}
