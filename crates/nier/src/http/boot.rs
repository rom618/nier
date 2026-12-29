use crate::http::extra_listener;
use crate::services::boot_status::{BootStatus, BootStep, HealthPhase};
use crate::services::peer::Peer;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde::Serialize;
use std::future::{Future, IntoFuture};
use std::sync::{Arc, OnceLock};
use tokio::net::TcpListener;
use tower::ServiceExt;
use utoipa::ToSchema;

const STARTING_PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="refresh" content="1">
<title>Nier</title>
<style>
body{margin:0;min-height:100vh;display:grid;place-content:center;font:1.0625rem system-ui,sans-serif;background:#e8e9eb;color:#26231e}
@media (prefers-color-scheme:dark){body{background:#141517;color:#e9e6df}}
</style>
</head>
<body>{text}</body>
</html>
"#;

#[derive(Serialize, ToSchema)]
pub struct BootHealthOut {
    ok: bool,
    phase: HealthPhase,
    step: BootStep,
    since: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pending: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    io: Option<u64>,
    pid: u32,
    build: &'static str,
    api: u32,
    error: &'static str,
}

#[derive(Clone)]
pub struct Gate {
    boot: Arc<BootStatus>,
    full: Arc<OnceLock<Router>>,
}

impl Gate {
    pub fn new(boot: Arc<BootStatus>) -> Self {
        Self { boot, full: Arc::new(OnceLock::new()) }
    }

    pub fn open(&self, router: Router) {
        assert!(self.full.set(router).is_ok(), "the gate is opened once");
    }
}

pub fn gate(g: Gate) -> Router {
    Router::new().fallback(dispatch).with_state(g)
}

async fn dispatch(State(g): State<Gate>, req: Request) -> Response {
    match g.full.get() {
        Some(r) => r.clone().oneshot(req).await.into_response(),
        None if wants_page(&req) => starting_page(&g.boot),
        None => starting(&g.boot),
    }
}

fn wants_page(req: &Request) -> bool {
    let html = req.headers().get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/html"));
    html && !super::web::is_api(req.uri().path())
}

/// Loads the same address again each second, so the interface opens as soon as the server is up.
fn starting_page(boot: &BootStatus) -> Response {
    let text = match boot.view().step {
        BootStep::Backup | BootStep::Migrate => "Updating the database",
        BootStep::Open | BootStep::Startup => "Nier is starting",
    };
    (StatusCode::SERVICE_UNAVAILABLE, [(header::CACHE_CONTROL, "no-store")], Html(STARTING_PAGE.replace("{text}", text))).into_response()
}

fn starting(boot: &BootStatus) -> Response {
    let v = boot.view();
    let error = match v.step {
        BootStep::Backup | BootStep::Migrate => "the database is being updated",
        BootStep::Open | BootStep::Startup => "Nier is starting",
    };
    let out = BootHealthOut {
        ok: false,
        phase: HealthPhase::Migrating,
        step: v.step,
        since: v.since,
        done: v.done,
        total: v.total,
        pending: v.pending,
        io: v.io,
        pid: std::process::id(),
        build: crate::BUILD_ID,
        api: crate::API_VERSION,
        error,
    };
    (StatusCode::SERVICE_UNAVAILABLE, axum::Json(out)).into_response()
}

pub struct Ready {
    pub main: Router,
    pub extra: Router,
}

pub async fn serve(listener: TcpListener, extra_addr: Option<String>, boot: Arc<BootStatus>, prepare: impl Future<Output = anyhow::Result<Ready>>) -> anyhow::Result<()> {
    let addr = listener.local_addr()?;
    let main_gate = Gate::new(boot.clone());
    let extra_gate = Gate::new(boot);
    let server = tokio::spawn(axum::serve(listener, gate(main_gate.clone()).into_make_service_with_connect_info::<Peer>()).into_future());
    if let Some(extra) = extra_addr {
        extra_listener::spawn(extra, gate(extra_gate.clone()));
    }
    let ready = match prepare.await {
        Ok(ready) => ready,
        Err(e) => {
            server.abort();
            return Err(e);
        }
    };
    main_gate.open(ready.main);
    extra_gate.open(ready.extra);
    tracing::info!(addr = %addr, "nier listening");
    server.await??;
    Ok(())
}
