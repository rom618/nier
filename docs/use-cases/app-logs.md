# App logs

As an agent diagnosing a Nier bug, I want the meaningful events of Nier around the time of a bug in the error tracker, so that I read what happened (worker start, ready, died, the ids involved) without reading the system journal.

As a user, I want these logs to hold ids, counts and durations only, so that nothing private (messages, paths, tool inputs, topic names) leaves Nier.

Log agent contract: `POST /api/v1/logs`, with the key of the errors DSN in the `X-Nier-Logs-Key` header.

- UC-applog-1 (local events) Trigger: a worker starts, gets ready and stops, a message is sent, a permission is asked. Each emits one `tracing` event with target `applog` (info and above); the layer turns it into a line (time, level, component, ids, message, fields) and the writer stores it in `app_logs` within a second. Ids use the keys `topic thread worker session item pending run proposal transcript event bug key`; other fields go to `fields`. Failure: a value that is not a short id or code (a path, a sentence) is stored as `(redacted)`.
- UC-applog-2 (shipping) Trigger: unshipped rows exist and an errors DSN is present. Every 5 s the shipper posts up to 500 rows above the cursor to the local log agent with the DSN key, then moves the cursor on a 200. 429 waits for the answer's Retry-After, 404 (old agent) waits 10 min, other failures back off from 5 s doubling to 5 min, 413 halves the batch, 400 skips the batch and counts it lost. No DSN or no `NIER_LOGS_URL`: logs stay local. A request to Nier is never slowed by logging or by an agent that hangs.
- UC-applog-3 (queue full) Trigger: events arrive faster than the writer drains (queue of 4096). The layer never blocks: the event is dropped and counted; the writer's next batch starts with a warn line `lines dropped` with the count.
- UC-applog-4 (retention) Trigger: the daily upkeep. Rows older than 14 days (`NIER_LOG_DAYS`) are deleted in chunks; rows lost before being shipped are counted in a warn line `unshipped lines lost`.
- UC-applog-5 (bug line) Trigger: `bugs::report_with` on every occurrence of a bug, even when the tracker event is held back by the hourly repeat window. It writes an error line (component `bugs`) with the fingerprint, the count and the context ids, so the logs around a tracker issue show every occurrence with the thread, worker and session involved.
