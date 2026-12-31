//! Which topic a folder belongs to, whatever links it or the topic's folder is reached by.

use crate::db::{DbError, Pool, transcripts as q};
use std::path::Path;

// `real_path`, not `resolved`: a session is matched through a junction on Windows too.
#[derive(Clone, Debug, Default)]
pub struct Folders {
    pub entries: Vec<(String, i64)>,
    pub legacy: String,
    pub general: Option<i64>,
}

impl Folders {
    /// Every folder a topic has had, resolved once: build it once for a scan or an import, then look up as often as needed.
    pub async fn of_topics(pool: &Pool) -> Result<Self, DbError> {
        let real = |p: String| crate::platform::real_path(Path::new(&p)).to_string_lossy().into_owned();
        Ok(Self { entries: q::folder_map(pool).await?.into_iter().map(|(p, id)| (real(p), id)).collect(), ..Self::default() })
    }
}

pub fn topic_for_cwd(cwd: &str, f: &Folders) -> Option<i64> {
    let slashed = |p: &str| crate::platform::dirs::slashed(Path::new(p)).trim_end_matches('/').to_string();
    let (cwd, legacy) = (slashed(&crate::platform::real_path(Path::new(cwd)).to_string_lossy()), slashed(&f.legacy));
    let best = f
        .entries
        .iter()
        .filter_map(|(p, id)| {
            let p = slashed(p);
            (!p.is_empty() && (cwd == p || cwd.starts_with(&format!("{p}/")))).then_some((p.len(), *id))
        })
        .max_by_key(|(len, _)| *len);
    if let Some((_, id)) = best {
        return Some(id);
    }
    (!legacy.is_empty() && cwd == legacy).then_some(f.general).flatten()
}
