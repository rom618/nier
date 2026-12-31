//! The secrets of webhooks: computed from a private key file or pasted from the site, never stored in the database.
use super::{get, pasted, publish, status};
use crate::AppState;
use crate::db::listeners::{self as q, ListenerRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::auth;
use crate::util::sync::lock;
use ring::hmac;
use serde::Serialize;
use std::sync::Mutex;
use utoipa::ToSchema;
use crate::util::said::shown;

pub const PASTED_MAX: usize = 4_096;
pub const PASTE_REFUSED: &str = shown!("secret: a text of 1 to 4096 characters");

/// Two first uses at once would each make a key, and one of the secrets shown would be wrong.
static MAKING: Mutex<()> = Mutex::new(());

#[derive(Serialize, ToSchema)]
pub struct SecretOut {
    /// What the site is told to call.
    pub address: String,
    pub secret: Option<String>,
}

/// The key file is made at its first use.
fn derived(state: &AppState, what: &str, hook_id: &str, secret_no: i64) -> ServiceResult<String> {
    let key = {
        let _one = lock(&MAKING);
        auth::ensure_client_token(&state.config.hook_key_path()).map_err(|e| ServiceError::Internal(format!("the webhook key file: {e}")))?
    };
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), format!("{what}:{hook_id}:{secret_no}").as_bytes());
    Ok(hex::encode(tag.as_ref()))
}

/// The secret Nier gives to a site that has a field for one.
pub fn given(state: &AppState, hook_id: &str, secret_no: i64) -> ServiceResult<String> {
    derived(state, "hook", hook_id, secret_no)
}

/// The end of the address of a site that only takes an address.
pub fn token(state: &AppState, hook_id: &str, secret_no: i64) -> ServiceResult<String> {
    derived(state, "address", hook_id, secret_no).map(|mut whole| {
        whole.truncate(32);
        whole
    })
}

pub fn local_base(state: &AppState) -> String {
    format!("http://{}", state.config.http_addr)
}

fn webhook(row: &ListenerRow) -> ServiceResult<&str> {
    row.hook_id.as_deref().ok_or_else(|| ServiceError::Conflict(shown!("only a webhook has a secret").into()))
}

/// The address to give the site, outside if one is set, and the secret a person may see.
pub async fn show(state: &AppState, id: i64) -> ServiceResult<SecretOut> {
    let row = get(state, id).await?;
    let hook_id = webhook(&row)?;
    let base = q::hook_address(&state.pool).await?.unwrap_or_else(|| local_base(state));
    let mut address = format!("{base}/hook/{hook_id}");
    let secret = match row.proof.as_deref() {
        Some("address") => {
            address = format!("{address}/{}", token(state, hook_id, row.secret_no)?);
            None
        }
        Some("pasted") => pasted::get(state, hook_id)?.filter(|kept| kept.from_site).map(|kept| kept.secret),
        _ => Some(given(state, hook_id, row.secret_no)?),
    };
    Ok(SecretOut { address, secret })
}

/// A new secret or address; the old one stops at once.
pub async fn renew(state: &AppState, id: i64) -> ServiceResult<SecretOut> {
    let row = get(state, id).await?;
    webhook(&row)?;
    if row.proof.as_deref() == Some("pasted") {
        return Err(ServiceError::Conflict(shown!("the site makes this secret: paste the site's new one").into()));
    }
    q::new_secret(&state.pool, id).await?;
    publish(state, row.thread_id).await?;
    show(state, id).await
}

/// Keeps the secret the person copied from the site.
pub async fn paste(state: &AppState, id: i64, secret: &str) -> ServiceResult<status::ListenerView> {
    let row = get(state, id).await?;
    let hook_id = webhook(&row)?;
    if row.proof.as_deref() != Some("pasted") {
        return Err(ServiceError::Conflict(shown!("this listener takes no secret from its site").into()));
    }
    let secret = secret.trim();
    if secret.is_empty() || secret.chars().count() > PASTED_MAX {
        return Err(ServiceError::BadRequest(PASTE_REFUSED.into()));
    }
    pasted::put(state, hook_id, secret, false)?;
    q::forget_proof(&state.pool, id).await?;
    publish(state, row.thread_id).await?;
    super::view(state, id).await
}
