//! Reads what was appended to sub-agent and terminal session files, for their tokens only.

use crate::AppState;
use crate::db::file_usage::{self as q, Tokens, Unread};
use crate::engine::claude_code::subagents::{PLUGIN_MESSAGE_ID, short_type_of};
use crate::engine::{EngineEventKind, transcript_parser};
use crate::error::ServiceResult;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};

const SLOT_MS: i64 = 600_000;
/// Stats and `/cost` read 35 days.
const KEEP_MS: i64 = 35 * 86_400_000;

struct Appended {
    rows: BTreeMap<(i64, String), Tokens>,
    offset: i64,
    last: String,
    model: String,
}

pub(super) async fn collect(state: &AppState, now: i64) -> ServiceResult<()> {
    for mut file in q::unread(&state.pool, now - KEEP_MS).await? {
        let Ok(meta) = std::fs::metadata(&file.path) else { continue };
        if (meta.len() as i64) < file.usage_offset {
            q::reset(&state.pool, file.id).await?;
            (file.usage_offset, file.usage_last, file.usage_model) = (0, String::new(), String::new());
        }
        let id = file.id;
        match tokio::task::spawn_blocking(move || appended(file)).await {
            Ok(Ok(read)) => q::add(&state.pool, id, &read.rows.into_iter().collect::<Vec<_>>(), read.offset, &read.last, &read.model).await?,
            Ok(Err(e)) => tracing::warn!(error = %e, "session file not read for its tokens"),
            Err(e) => tracing::warn!(error = %e, "session file not read for its tokens"),
        }
    }
    Ok(())
}

/// Complete lines only, from where the last read stopped.
fn appended(file: Unread) -> std::io::Result<Appended> {
    let mut read = Appended { rows: BTreeMap::new(), offset: file.usage_offset, last: file.usage_last, model: file.usage_model };
    let Some(mut parser) = transcript_parser(&file.engine) else { return Ok(read) };
    parser.resume_model(&read.model);
    let mut handle = File::open(&file.path)?;
    handle.seek(SeekFrom::Start(read.offset as u64))?;
    let mut reader = BufReader::new(handle);
    let mut line = Vec::new();
    let mut plugin = None;
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            break;
        }
        read.offset += n as i64;
        for event in parser.parse_line(&String::from_utf8_lossy(&line)) {
            let (Some(ts), EngineEventKind::Usage { model, input, cache_write, cache_read, output, message_id }) = (event.ts, event.kind) else { continue };
            // One answer is written on several lines, which two reads can cut apart.
            if message_id == read.last {
                continue;
            }
            read.last = message_id;
            if input + cache_write + cache_read + output == 0 {
                continue;
            }
            // Claude did not answer these, so they are no part of its meter.
            let model = if read.last.starts_with(PLUGIN_MESSAGE_ID) { plugin.get_or_insert_with(|| format!("plugin:{}", short_type_of(file.path.as_ref()))).clone() } else { model };
            let sum = read.rows.entry((ts - ts.rem_euclid(SLOT_MS), model)).or_default();
            sum.input += input;
            sum.cache_write += cache_write;
            sum.cache_read += cache_read;
            sum.output += output;
        }
    }
    read.model = parser.model().to_string();
    Ok(read)
}
