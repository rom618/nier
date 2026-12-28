use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::internal::TOKEN_HEADER;
use crate::services::auth::{self, PHONE_COOKIE, SESSION_COOKIE};
use crate::services::bugs::{self, BugKind};
use crate::services::previews;
use crate::services::phone_rights;
use crate::services::phones;
use crate::services::peer::{self, Peer, ProcPeer, Verdict};
use axum::Json;
use axum::extract::{ConnectInfo, MatchedPath, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use std::net::IpAddr;
use std::sync::Arc;

/// What holds the workers' terminals.
const TERMINALS: &str = if cfg!(windows) { "terminal host" } else { "tmux server" };

pub const CLIENT_HEADER: &str = "x-nier-client";
pub const GATE_HEADER: &str = "x-nier-gate";

#[derive(Deserialize)]
pub struct CodeQuery {
    pub code: String,
}

#[utoipa::path(get, path = "/auth/sso", params(("code" = String, Query)), responses((status = 303, description = "sets the session cookie, redirects to /"), (status = 401, description = "bad code"), (status = 403, description = "user not allowed")))]
pub async fn sso(State(state): State<AppState>, Query(q): Query<CodeQuery>, jar: CookieJar) -> ServiceResult<(CookieJar, Redirect)> {
    let token = auth::sign_in(&state, &q.code).await?;
    let cookie = Cookie::build((SESSION_COOKIE, token)).http_only(true).same_site(SameSite::Strict).path("/").max_age(time::Duration::days(30)).build();
    Ok((jar.add(cookie), Redirect::to("/")))
}

fn peer_of(req: &Request) -> Option<Peer> {
    req.extensions().get::<ConnectInfo<Peer>>().map(|c| c.0.clone())
}

async fn verdict_of(peer: Option<Peer>) -> Verdict {
    match peer {
        Some(peer) => peer.verdict(Arc::new(ProcPeer)).await,
        None => Verdict::Unknown("no connection info".into()),
    }
}

const FORWARDED: &str = "x-forwarded-for";

/// The address of the device the proxy on this computer answers: it writes it last in `X-Forwarded-For`.
pub fn device_of(headers: &HeaderMap) -> Option<IpAddr> {
    let value = headers.get_all(FORWARDED).iter().next_back()?.to_str().ok()?;
    value.rsplit(',').next()?.trim().parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
}

/// Why the caller cannot be a phone, or none.
async fn not_a_phone(state: &AppState, headers: &HeaderMap, peer: Option<Peer>) -> Option<String> {
    let proxied = state.config.phone_address().is_some_and(|a| a.starts_with("https://"));
    match verdict_of(peer).await {
        Verdict::Agent { pid, pane_comm } => return Some(format!("an agent's process sent it: pid {pid}, {pane_comm} in Nier's agent sessions")),
        Verdict::Unknown(reason) => return Some(format!("Nier could not tell which process sent it: {reason}")),
        Verdict::Remote => return Some("it did not come through this computer's proxy".into()),
        Verdict::Root if proxied && !headers.contains_key(FORWARDED) => return Some("the proxy did not name the device".into()),
        Verdict::Root | Verdict::NotAgent => {}
    }
    if !headers.contains_key(FORWARDED) {
        return None;
    }
    let phone = device_of(headers).is_some_and(|ip| peer::is_phone_address(ip, peer::is_ours));
    (!phone).then(|| "the proxy was not called by another device of the private network".into())
}

async fn refuse_unless_phone(state: &AppState, headers: &HeaderMap, peer: Option<Peer>, what: String) -> Option<Response> {
    let reason = not_a_phone(state, headers, peer).await?;
    bugs::report(state, BugKind::ClientTokenFromAgent, Some("phone"), &format!("a phone's key or code was refused at {what}: {reason}")).await;
    Some(ServiceError::Forbidden(format!("a phone's key or code was refused: {reason}")).into_response())
}

pub async fn require_phone_caller(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let peer = peer_of(&req);
    let what = format!("{} {}", req.method(), req.uri().path());
    if let Some(refused) = refuse_unless_phone(&state, &req.headers().clone(), peer, what).await {
        return refused;
    }
    next.run(req).await
}

async fn refuse_agent(state: &AppState, peer: Option<Peer>, what: String) -> Option<Response> {
    match verdict_of(peer).await {
        Verdict::NotAgent | Verdict::Remote => None,
        Verdict::Agent { pid, pane_comm } => {
            bugs::report(state, BugKind::ClientTokenFromAgent, None, &format!("pid {pid} ({pane_comm}) under Nier's {TERMINALS} reached {what}")).await;
            Some(ServiceError::Forbidden(format!("Nier's own key was sent by an agent's process (pid {pid}, {pane_comm} in Nier's agent sessions); agents use their own key: NIER_AGENT_KEY with the nier skill, or Nier's MCP tools; if a route is missing, ask the person")).into_response())
        }
        verdict @ (Verdict::Unknown(_) | Verdict::Root) => {
            let reason = if let Verdict::Unknown(reason) = verdict { reason } else { "a process of root holds the socket".into() };
            bugs::report(state, BugKind::ClientTokenFromAgent, None, &format!("could not tell which process sent the key to {what}: {reason}")).await;
            Some(ServiceError::Forbidden(format!("Nier could not tell which process sent its key ({reason}); refused")).into_response())
        }
    }
}

/// A browser names the page that sends a write in `Origin`: only Nier's own page may use a phone's cookie.
fn same_origin(headers: &HeaderMap, address: Option<&str>) -> bool {
    let value = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let split = |url: Option<&str>| url.and_then(|u| u.split_once("://")).map(|(scheme, host)| (scheme.to_string(), host.to_string()));
    matches!((split(value(header::ORIGIN)), split(address), value(header::HOST)), (Some((scheme, from)), Some((ours, _)), Some(host)) if scheme == ours && from.eq_ignore_ascii_case(host))
}

pub async fn computer_while_phones_off(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let own = req.headers().get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).is_some_and(|key| auth::constant_time_eq(key, &state.client_token));
    if !own {
        return crate::http::web::fallback(State(state), req).await;
    }
    next.run(req).await
}

pub async fn require_person(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    if req.headers().contains_key(TOKEN_HEADER) {
        bugs::report(&state, BugKind::AnswerFromWorker, None, &format!("a worker token reached {}", req.uri().path())).await;
        return ServiceError::Forbidden("workers cannot use this API".into()).into_response();
    }
    let client = req.headers().get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
    let gate = req.headers().get(GATE_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
    let jar = CookieJar::from_headers(req.headers());
    let cookie = jar.get(SESSION_COOKIE).map(|c| c.value().to_string());
    let phone_key = jar.get(PHONE_COOKIE).map(|c| c.value().to_string());
    match auth::person_from_headers(&state, client.as_deref(), gate.as_deref(), phone_key.as_deref(), cookie.as_deref()).await {
        Ok(Some(person)) => {
            if (person.session == "client" || person.session == auth::GATE_SESSION)
                && let Some(refused) = refuse_agent(&state, peer_of(&req), format!("{} {}", req.method(), req.uri().path())).await
            {
                return refused;
            }
            if let Some(id) = person.phone {
                let headers = req.headers().clone();
                if let Some(refused) = refuse_unless_phone(&state, &headers, peer_of(&req), format!("{} {}", req.method(), req.uri().path())).await {
                    return refused;
                }
                if let Err(e) = phones::admit(&state, id, device_of(&headers)).await {
                    return e.into_response();
                }
            }
            if person.read_only && !matches!(*req.method(), Method::GET | Method::HEAD) && !previews::is_mint_path(req.uri().path()) {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": "read-only", "hint": "this view is read-only"}))).into_response();
            }
            if person.phone.is_some() && !matches!(*req.method(), Method::GET | Method::HEAD) && !same_origin(req.headers(), state.config.phone_address()) {
                return ServiceError::Forbidden("a phone's write needs an Origin equal to the Host".into()).into_response();
            }
            if person.limited && !phone_rights::allows(req.method().as_str(), req.extensions().get::<MatchedPath>().map(MatchedPath::as_str)) {
                return ServiceError::ComputerOnly.into_response();
            }
            req.extensions_mut().insert(person);
            next.run(req).await
        }
        Ok(None) => ServiceError::Unauthorized.into_response(),
        Err(e) => e.into_response(),
    }
}
