# Architecture

How Nier is built and the rules the code follows. The behaviour seen by the user is described feature by feature in
[use-cases](use-cases/); the routes are in [api.yaml](../api.yaml) and [api-agent.yaml](../api-agent.yaml).

## Overview

```text
desktop app or browser  --HTTP and event stream-->  nier serve  --terminal, pipes-->  claude, codex, agy, pi
                                                        |  ^                               |
                                                     nier.db +---- unix socket (MCP tools, hooks) ----+
```

One server, `nier serve`, runs on the user's computer. It starts the agents, reads what they write, stores it and streams it to
the app. An agent started by Nier is called a worker.

Words used in the code:

- **topic**: a piece of work, with a folder; kinds are task, area (groups others) and chat (the one free conversation);
- **thread**: one conversation in a topic; it owns its engine, model and effort;
- **engine**: Claude Code, Codex, Antigravity (`agy`) or pi;
- **item**: something someone must act on: question, permission, script, to-do, proposal;
- **slot**: a numbered place (1 to 20) in the header.

## Code

| Folder | Role |
| --- | --- |
| `crates/nier/src/http/` | routes of the app: read the request, call one service, map the result |
| `crates/nier/src/http/agent/` | routes for agents under `/api/agent`, over the same services |
| `crates/nier/src/internal/` | routes of the unix socket, for workers |
| `crates/nier/src/services/` | every rule and every write |
| `crates/nier/src/services/workers/` | life of the workers |
| `crates/nier/src/engine/` | one adapter per engine, and a scripted one for tests |
| `crates/nier/src/db/` | SQL only; migrations in `crates/nier/migrations/` |
| `crates/nier/src/platform/` | what differs between Linux and Windows |
| `crates/nier/src/cli/` | the `nier` subcommands |
| `crates/nier-runner/` | a separate library that decides which heavy jobs fit in memory; the server does not use it yet |
| `client/` | React and TypeScript interface; `client/src-tauri/` wraps it as a desktop app |
| `mods/` | Claude Code plug-ins loaded in each worker: `nier` (skills), `keepalive-fork` (cache warming), `context` (the context figure of Claude Code) |

Rules between layers, enforced by [tests](development.md#tests-that-protect-the-structure):

- Handlers hold no SQL and no rules. `sqlx` appears only in `db/`.
- Services form no cycle. Shared view types are in `services/model/`; a service that must drive workers uses the
  `WorkerControl` port in `services/ports.rs`.
- Engines import nothing above them. Services ask what an engine can do, never which one it is.
- Only `workers/state.rs` changes the status of a worker, through a pure `transition`; only `workers/projection.rs` writes its row.

## Data

`nier.db` (SQLite) holds the conversations with their search index, topics, threads, workers, items, sessions and bugs.
Times are UTC in Unix milliseconds.

- A write transaction starts with `db::begin_write` (`BEGIN IMMEDIATE`). One that reads first and writes later can fail in a way
  waiting cannot repair.
- The database uses WAL with `synchronous = NORMAL`: a power cut can lose the last commits and does not damage the file. A crash of
  Nier loses nothing.
- A message, its search row and the date of its topic are written in one transaction.
- The file is copied before a migration, and a clean copy is made every day ([setup](setup.md#where-things-are)).

Each topic has two folders, named by its id so that a rename moves nothing:

| Folder | Subfolders | Use |
| --- | --- | --- |
| `<topics>/<id>` | `in`, `out`, `pending`, `handoffs` | files exchanged with the user; to be backed up |
| `<scratch>/<id>` | `work`, `tmp`, `out` | clones, builds, throwaway files |

Paths into a topic go through `topic_files::resolve`, which refuses absolute paths, `..`, hidden first segments and links that
leave the folder. Rules: [topic files](use-cases/topic-files.md).

## Engines

`engine/kind.rs` and `engine/profile.rs` hold one entry per engine with its capabilities, efforts and defaults. `GET /api/engines`
gives them to the client. To add an engine: one kind, one profile, its adapter, its place in `MultiEngine`, and its session
discovery in `services/transcripts.rs`.

| | Claude Code | Codex | Antigravity | pi |
| --- | --- | --- | --- | --- |
| Runs as | interactive program in a terminal | `codex app-server` | `agy acp` | interactive program in a terminal |
| Nier reads | its session file | its output | its output | its session file |
| Permissions | asked | all approved | all approved, optional guard hook | all approved |
| Message during a turn | yes | yes | waits for the end | yes |
| Resume a session | yes | yes | yes | no, uses a summary |
| Forms, side questions, background shells | yes | no | no | no |

- On Linux, workers run in Nier's own tmux server. `tmux -L nier attach -t nier-<worker id>` shows one. Your own tmux is never
  touched. On Windows, a separate terminal host process plays this role.
- Codex and Antigravity read from a named pipe that outlives a restart of Nier. The position already read is saved next to it.
- Claude Code is only used interactively, never with `claude -p`.
- Session ids are chosen by Nier and passed at start, not guessed.
- pi reads Nier's tools from `.pi/mcp.json` in the topic; Nier merges its entry and refuses to start if that file is not valid.
- The list of Claude models is written by hand in `services/models.rs` and `client/src/logic/meta.ts`.

## Life of a worker

1. A message starts the worker if none runs. Its first, hidden turn is the bootstrap: rules, notes, last messages, latest summary.
2. When the conversation has been idle for a while, Nier asks for a summary (a handoff, in `handoffs/<thread id>/`) and stops the
   worker. The request comes five minutes before the provider's cache expires (55 minutes for a one-hour cache), or later if the
   conversation is being kept warm. If the cache is already cold (the computer slept, or it lives five minutes), Nier stops the
   worker without asking anything. A worker with a background shell or sub-agent still running counts as busy.
3. At the next message, Nier resumes the real session if the provider's cache is probably still warm and the context is not nearly
   full. Otherwise it starts afresh from the summary. "Resume full context" forces the first.
4. A change of model, effort or permission mode restarts the worker on the same session, after the turn if it is busy.

A restart of Nier does not stop workers: it finds them again. Hidden turns are marked `internal` and never shown.
Rules: [resume](use-cases/resume-full.md), [rewind](use-cases/rewind.md), [model and effort](use-cases/model-effort.md).

**Cache warming.** Nier keeps the cache of large idle Claude Code conversations alive: none under 50,000 tokens. With a
usage source, up to 2 hours idle under 200,000 and up to 5 hours above; without one, on the limits Claude Code reports, up
to 2 hours and within 2% of what Claude Code's turns cost. It stops when limits are nearly reached or unknown, or when "Keep
conversations warm" is unticked. Codex, agy and pi report nothing about their cache, so Nier shows nothing of it.

## Messages

- Sending never waits for the agent. The message is stored, answered, then delivered in order by one lane per thread.
  States are queued, sent, read and failed; a failed one can be sent again or withdrawn.
- A message is "read" when it appears in the agent's session. One that does not appear is repaired once (Enter, or sent again),
  then marked as failed. Nier never submits text it did not write.
- For engines that cannot take a message during a turn, it waits in `held_messages` and goes at the end. `Ctrl+Enter` sends now.
- What Nier writes itself starts with a `<nier-app>` line, so that an agent or a permission judge never takes it for the user's words.
  What the user typed or chose is sent without it, on its own.
- Agents can write to another topic (`message_topic`), at most 10 messages to a thread in 10 minutes.
- Slash commands are in `services/commands.rs`. Those that would open a Claude Code dialog nobody sees are refused.

Rules: [sending](use-cases/send.md), [queue](use-cases/queue.md), [commands](use-cases/commands.md).

## Questions and permissions

Claude Code runs `nier hook permission` for each request. The hook waits on the socket until the user answers in the app.

- If Nier cannot be reached for 2 minutes, the hook refuses with the reason. Claude Code never falls back to a dialog in a terminal
  nobody looks at.
- A request still open when Nier restarts stays open. One whose agent has gone expires.
- Only a person answers. A worker that tries is refused and reported.
- Writing a message while a form is open closes the form, and the agent is told to read the message first.
- A plan is approved with Claude Code's own choices; Nier presses the matching key.

Rules: [permissions](use-cases/permissions.md), [forms](use-cases/forms.md).

## Items, tasks and scripts

- An item belongs to a person or to an agent. Agents' tasks are items too, and do not count as waiting for the user.
- Tasks can follow one another or wait for a date. A loop, or finishing before what comes first, is refused. When a date comes, Nier wakes
  the agent, at most 3 times a day.
- An answer that does not block the agent goes with the user's next message, or at once with "Send now".
- Answers to the questions of one conversation given one after the other reach the agent in one message: while another question is
  still open, an answer waits up to 2 seconds for the next one.
- An answer is stored before it is sent, and sending it does not depend on the window's request. One the agent did not get is shown as
  waiting to be sent, and Nier sends it again by itself.
- A proposal (create, split, merge, move) changes nothing until accepted, and shows what it will do.
- Scripts run only from the user's click. The path is never pasted into a shell line. A script outlives a restart of Nier, and its
  output goes to a log next to it.

Rules: [to-do](use-cases/todo.md), [road map](use-cases/roadmap.md), [scripts](use-cases/scripts.md),
[proposals](use-cases/proposals.md).

## Changing topics, and undo

Merge, split, move, rename and archive live only in `services/topic_change/`. Each is one transaction, recorded with the state before and
after in `sort_applied`, and can be undone until a later change depends on it. They are refused while an agent concerned is working or waiting.
Accepted proposals and agent routes use the same code.

## History

Every 10 minutes, once the user has [turned it on](setup.md#bring-in-your-earlier-terminal-sessions), Nier looks for sessions run outside it, links them to a topic by the folder they started in, and imports them read-only.
Text goes through `services/redact.rs` before it reaches the database. Imported events carry a `transcript_id` and are excluded from the live
conversation. Rules: [history](use-cases/history.md), [session sort](use-cases/session-sort.md).

## Agent API

`/api/agent` takes `Authorization: Bearer <key>`. `GET /api/agent` describes it. Keys are stored as hashes with a read or write scope; each worker
gets its own, revoked when it ends.

- Routes that reorganise are dry runs unless `dry_run` is `false`. Writes are logged under the name of the key, and topic and item changes can be undone.
- No route answers a question, approves a permission or runs a script.

Rules: [agent API](use-cases/agent-api.md).

## Security

- The app sends the token of `~/.local/state/nier/client-token`. A browser uses single sign-on; a phone goes through a proxy secret and can only read, or is paired with phone access.
- Phone access is off unless `NIER_PHONE_URL` is set. Off, no phone pairs or connects, no phone key is read and the phone routes answer 404, except that the computer's own key still lists and removes phones (`GET /api/phones`, `DELETE /api/phones/{id}`). On, a phone's key and a pairing code (`/auth/phone`) are taken only from a caller that can be a phone: not an agent's process, and through the proxy on this computer, which must name (`X-Forwarded-For`) a Tailscale address that is not this computer's. Pairing asks Tailscale whose device it is: it must belong to the same Tailscale user as this computer (a tagged device or computer is refused), and the window announces each new phone. An agent on another device of that network, or one that can act as root here (`sudo`, the `docker` group), is not told apart from a phone. An agent's detached process (`setsid`, `systemd-run`) is not recognised and can pass as a phone if it has a key or a code; serve nothing else on that `ts.net` name, since a browser sends the phone's cookie to every port of it.
- A phone's key is tied to the Tailscale addresses of its phone, IPv4 and IPv6, asked from `tailscale whois` at pairing: another device using it is refused, and `GET /api/phones` shows when and from where (`refused_at`, `refused_from`). If those addresses change (Tailscale reinstalled, device removed from the network and added again), remove the phone and add it again.
- Whoever holds the unlocked phone can make an agent run commands as you; Remove stops the phone, not the agents it started. The routes a phone may call are listed in `services/phone_rights.rs`, any other one answering 403 `computer-only`; no script, no Allow always, no permission mode, engine or model, no shell line or slash command. It accepts, refuses and undoes proposals, sort proposals included, as the computer does.
- Requests with the app's token are refused when they come from an agent's process. The token, the agent key and the proxy secret are also denied
  to Claude Code in its settings.
- HTML previews use a random address valid once, for 60 seconds, in a sandbox.
- Markdown never becomes raw HTML, and images from the web are not loaded.
- [Listeners](use-cases/listeners.md): `/hook/...` is the only route that takes no app token; each call must hold the proof of its listener. From outside it has a port of its own (`NIER_HOOK_PORT`) on this computer that serves nothing else. Webhook secrets are not in the database: they are computed from `hook-key` or kept in `hook-secrets.json`, both beside the app's token, private to you and denied to Claude Code like it. What a site sends is outside text: an agent reads it only where you ticked it, marked as data, which lowers the risk of it being obeyed without removing it. A listener's command runs as you, from what you wrote or accepted, never from what was received.

**Limit:** agents run as your user. These measures stop accidents and shortcuts, not an agent determined to get round them, on Linux or on
Windows.

**Limit on a Mac:** a phone that comes through a proxy run by root (`tailscale serve` with a system-wide Tailscale) is refused. Nier cannot
see which process of root holds a connection there, and refuses what it cannot tell.

## Upkeep

Every day, `services/upkeep.rs` does the following. It never follows links.

| What | When |
| --- | --- |
| entries of a topic's `tmp/` | not changed for 30 days; at once when the topic is archived (moved to `trash/`) |
| files of 50 MB or more in `out/` | moved to the scratch `out/` |
| git worktrees in `work/` | idle for 24 hours, merged, with nothing that exists only there |
| Rust build folders in `work/` | not changed for 3 days and not in use; sooner when the disk is nearly full |
| session files the user chose to discard | 30 days after |
| Nier's logs | after `NIER_LOG_DAYS` |

`POST /api/agent/scratch/sweep` shows what would go, what stays and why.

## Logs and errors

`services/applog.rs` writes structured lines with a fixed text and ids only. A value that is not a short code is stored as `(redacted)`. Logging
never delays a request: when its queue is full, lines are dropped and counted. `services/bugs.rs` groups errors by fingerprint and sends each at most once an hour,
if an [address](configuration.md#sign-in-errors-and-logs) is set. A changed wording in Claude Code is reported as `EngineWordingDrift`.

## Client

- Nothing the user does waits for the server. The result shows at once, and a failure takes it back and says why.
- The interface follows the server's event stream; the server decides, the client shows.
- An older window relaunches itself when a newer app is installed.

Details: [client/README.md](../client/README.md).
