use crate::util::said::shown;
use crate::AppState;
use crate::db::topic_roles as q;
use crate::error::{ServiceError, ServiceResult};

pub const UPDATE: &str = "update";

pub async fn is_update(state: &AppState, topic_id: i64) -> ServiceResult<bool> {
    Ok(q::role_of(&state.pool, topic_id).await?.as_deref() == Some(UPDATE))
}

pub async fn ensure_not_update(state: &AppState, topic_id: i64) -> ServiceResult<()> {
    if is_update(state, topic_id).await? {
        return Err(ServiceError::BadRequest(shown!("nier-update takes no work from other topics").into()));
    }
    Ok(())
}

pub async fn ensure_free(state: &AppState, topic_ids: &[i64]) -> ServiceResult<()> {
    for id in topic_ids {
        if is_update(state, *id).await? {
            return Err(ServiceError::Conflict(shown!("nier-update is Nier's own topic: it cannot be renamed, merged, moved, split or archived").into()));
        }
    }
    Ok(())
}
