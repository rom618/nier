use crate::util::said::shown;
use crate::AppState;
use crate::config::Config;
use crate::db::{now_ms, phones as q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::auth::{self, Person};
use crate::services::bugs::{self, BugKind};
use crate::services::stream::StreamMsg;
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Serialize;
use std::future::Future;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::Instant;
use utoipa::ToSchema;

pub use crate::db::phones::PhoneRow;

pub const CODE_TTL: Duration = Duration::from_secs(300);
const CODE_HEX_CHARS: usize = 32;
const SEEN_EVERY_MS: i64 = 60 * 1000;

struct Pairing {
    code_hash: String,
    expires: Instant,
}

pub struct Phones {
    pairing: Mutex<Option<Pairing>>,
    removed: broadcast::Sender<i64>,
}

impl Default for Phones {
    fn default() -> Self {
        Self { pairing: Mutex::default(), removed: broadcast::channel(16).0 }
    }
}

impl Phones {
    fn offer(&self, code: &str) {
        *self.pairing.lock().unwrap_or_else(PoisonError::into_inner) = Some(Pairing { code_hash: auth::hash(code), expires: Instant::now() + CODE_TTL });
    }

    fn take(&self, code: &str) -> bool {
        let mut slot = self.pairing.lock().unwrap_or_else(PoisonError::into_inner);
        let good = slot.as_ref().is_some_and(|p| p.expires > Instant::now() && auth::constant_time_eq(&p.code_hash, &auth::hash(code)));
        if good {
            *slot = None;
        }
        good
    }
}

#[derive(Serialize, ToSchema)]
pub struct PairView {
    pub url: String,
    pub svg: String,
    pub expires: i64,
}

#[derive(Serialize, ToSchema)]
pub struct PhonesView {
    pub on: bool,
    pub os: String,
    pub phones: Vec<PhoneRow>,
}

pub fn computer_only(person: &Person) -> ServiceResult<()> {
    if person.session != auth::CLIENT_SESSION {
        return Err(ServiceError::Forbidden(shown!("only the computer manages phones").into()));
    }
    Ok(())
}

fn address(config: &Config) -> ServiceResult<&str> {
    config.phone_address().ok_or_else(|| ServiceError::Forbidden(shown!("phone access is off: NIER_PHONE_URL is not set to an https:// address without a path").into()))
}

pub fn pair(state: &AppState) -> ServiceResult<PairView> {
    let base = address(&state.config)?;
    let mut code = auth::random_token();
    code.truncate(CODE_HEX_CHARS);
    let url = format!("{base}/#pair={code}");
    let qr = QrCode::new(url.as_bytes()).map_err(|e| ServiceError::Internal(format!("QR code: {e}")))?;
    let svg = qr.render::<svg::Color>().build();
    state.phones.offer(&code);
    Ok(PairView { url, svg, expires: now_ms() + CODE_TTL.as_millis() as i64 })
}

/// Spends the code and returns the new phone's key, which is kept nowhere.
pub async fn connect(state: &AppState, code: &str, name: &str, device: Option<IpAddr>) -> ServiceResult<String> {
    address(&state.config)?;
    let name = name.trim();
    if name.is_empty() {
        return Err(ServiceError::BadRequest(shown!("the phone needs a name").into()));
    }
    if !state.phones.take(code) {
        return Err(ServiceError::Unauthorized);
    }
    let addresses = match device {
        Some(ip) => addresses_of(state, ip).await?,
        None => String::new(),
    };
    let key = auth::random_token();
    q::insert(&state.pool, name, &auth::hash(&key), "phone", &addresses, now_ms()).await?;
    state.bus.send(StreamMsg::Phone { name: name.to_string() });
    Ok(key)
}

/// Both families: a phone uses IPv4 or IPv6 as it pleases, and pairing shows only one.
async fn addresses_of(state: &AppState, device: IpAddr) -> ServiceResult<String> {
    let asked = |e: String| ServiceError::Internal(format!("Nier could not ask Tailscale about this phone: {e}"));
    let found = state.tailnet.device(device).await.map_err(asked)?;
    let ours = state.tailnet.own_user().await.map_err(asked)?;
    if found.user.is_none() || found.user != ours {
        return Err(ServiceError::Forbidden(shown!("this device belongs to another Tailscale user than this computer, or one of the two is tagged: only your own phone can connect").into()));
    }
    let mut all = found.addresses;
    if !all.contains(&device) {
        all.push(device);
    }
    Ok(all.iter().map(IpAddr::to_string).collect::<Vec<_>>().join(" "))
}

/// A key works only from the addresses its phone had at pairing, or only without the proxy if it was paired without it.
pub async fn admit(state: &AppState, id: i64, from: Option<IpAddr>) -> ServiceResult<()> {
    let device = q::device(&state.pool, id).await?.ok_or(ServiceError::Unauthorized)?;
    let mut bound = device.addresses.split_whitespace().peekable();
    let same = match from {
        Some(ip) => bound.any(|a| a.parse() == Ok(ip)),
        None => bound.peek().is_none(),
    };
    let now = now_ms();
    if !same {
        let from = from.map(|ip| ip.to_string());
        q::refused(&state.pool, id, from.as_deref(), now).await?;
        let origin = from.as_deref().unwrap_or("this computer, without the proxy");
        bugs::report(state, BugKind::ClientTokenFromAgent, Some("phone"), &format!("the key of phone {id} was refused from another device: {origin}")).await;
        return Err(ServiceError::Forbidden(shown!("this phone's key is tied to another device, or the phone's Tailscale address changed: at the computer, remove the phone and add it again").into()));
    }
    if now - device.last_seen >= SEEN_EVERY_MS {
        q::touch(&state.pool, id, now).await?;
    }
    Ok(())
}

pub async fn list(state: &AppState) -> ServiceResult<PhonesView> {
    let phones = q::list(&state.pool, now_ms() - auth::PHONE_UNUSED_MS).await?;
    Ok(PhonesView { on: state.config.phone_address().is_some(), os: std::env::consts::OS.into(), phones })
}

pub async fn remove(state: &AppState, id: i64) -> ServiceResult<()> {
    if !q::delete(&state.pool, id).await? {
        return Err(ServiceError::NotFound);
    }
    let _ = state.phones.removed.send(id);
    Ok(())
}

/// Resolves when this phone is removed; never for a caller that is not a phone.
pub async fn removal(state: &AppState, phone: Option<i64>) -> ServiceResult<impl Future<Output = ()> + Send + use<>> {
    let mut removed = state.phones.removed.subscribe();
    if let Some(id) = phone
        && !q::exists(&state.pool, id).await?
    {
        return Err(ServiceError::Unauthorized);
    }
    Ok(async move {
        let Some(id) = phone else { return std::future::pending().await };
        while let Ok(gone) = removed.recv().await {
            if gone == id {
                break;
            }
        }
    })
}
