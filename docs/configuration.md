# Configuration

Nier works without any of this. Settings are `NAME=value` lines in `~/.config/nier/nier.env`. Use absolute paths: `~` and
`$HOME` are not expanded there. Restart Nier to apply them (`systemctl --user restart nier`, or `nier service restart nier`
on Windows). Lists of paths are separated by `:`, or by `;` on Windows.

The look, text size, notifications and shortcuts are in the app, under Settings.

## Models and agents

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_MODEL` | Claude Code model when a conversation sets none | `opus` |
| `NIER_EFFORT` | Claude Code effort when a conversation sets none | `medium` |
| `NIER_SORT_MODEL` | model that proposes how to tidy topics | `opus` |
| `NIER_CODEX_MODEL`, `NIER_PI_MODEL` | default model for Codex and pi | the agent's own |
| `NIER_AGY_MODEL` | default model for Antigravity | `gemini-4-neon` |
| `NIER_MODELS_COMMAND` | command that lists the models of Codex and pi, run as `<command> --tool <engine> --json` | none: Claude Code and Codex are asked for their models, pi has no list |
| `NIER_CLAUDE_BIN` | the `claude` program | `claude`; on Windows `%USERPROFILE%\.local\bin\claude.exe` |
| `NIER_CODEX_BIN`, `NIER_AGY_BIN` | the Codex and Antigravity programs | `codex`, `agy` |
| `NIER_PI_BIN` | the pi program | `~/.pi/agent/bin/pi` |
| `NIER_HOLD_ENGINES` | agents whose messages wait in Nier until the current turn ends, separated by commas (`claude-code`, `codex`, `pi`) | none: sent at once. Antigravity always waits |
| `NIER_IDLE_SWAP_SECS` | quiet time before an idle conversation is put away with a summary | `3300` |
| `NIER_CHAT_IDLE_CLEAR_SECS` | quiet time before Chat starts afresh; its history stays | `3600`; `0` turns it off |

### What agents are given

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_RULES_REPO` | the [rules repository](use-cases/rules.md#a-rules-repository), a git address or a folder, without password or token; then not changed from the screen | none: plugged in from Settings, Rules |
| `NIER_WORKER_APPEND_PROMPT_FILE` | rules file given as written to the workers of all four engines, read at each start; a resumed Claude Code or Antigravity conversation can keep the text it began with; every engine keeps the person's own instructions and gets these beside them; Codex has one field for both, so Nier sends your `developer_instructions` followed by the rules in `<nier_rules>` tags, and adds that message to a resumed conversation that does not have it; refused together with a rules repository: move its text there | none |
| `NIER_WORKER_PLUGIN_DIRS` | list of Claude Code plug-in folders loaded in each agent; replaces the bundled ones, empty loads none | the bundled `mods/` |
| `NIER_WORKER_DISABLED_PLUGINS` | Claude Code plug-ins turned off in Nier, `<plugin>@<marketplace>` separated by commas | none |
| `NIER_CHAT_DENIED_TOOLS` | tool names also refused to Chat's Claude Code worker, separated by commas, for plug-in tools that start agents | none |
| `NIER_RUNNER` | `built-in` records for each command an agent starts with `nier run -- <command>` its program's name (for `sh -c` and the like, the shell's), how it ended, processor time, memory, disk and times, for 90 days. Never its text: the command and its folder are hashed with a secret of this computer. No queue and no limit. Applies from the next start of Nier | `off` |
| `NIER_AGENT_RULES_FILE` | JSON file of model roles and `subagents.*` settings for agents started by Nier; checked at start, and a bad file stops it; without it nothing holds sub-agents back: any engine, full access and network from every conversation that is not in plan mode, and no question to the person; `subagents.engines`, `subagents.only_listed`, `subagents.network` and `subagents.ask_for` (`listed`, `other_family`, `all`) set limits; `subagents.plugin_engines` maps an agent type answered by a plug-in, without its prefix, to the engine that answers it (`{"large": "agy"}`), else no engine is shown for it | none |
| `NIER_AGY_CONTEXT_COMMAND` | command run in the topic folder at each Antigravity start (20 s at most); its output joins the system prompt | none |
| `NIER_AGY_GUARD` | command of a hook that checks Antigravity's actions. When set, Antigravity starts only if its hooks file runs exactly this command on every tool | none: nothing checks it |
| `NIER_AGY_HOOKS` | Antigravity's hooks file | `~/.gemini/config/hooks.json` |

A plug-in that a managed Claude Code policy turns on cannot be turned off from here.

### Captures

`NIER_CAPTURE=on` (default `off`) gives agents the `capture` tool: pictures of a page of this computer or of an HTML file of
the topic, taken by a browser in a container made for the call, which can reach this computer only. It needs Linux with Docker: on another system the tool
answers that and nothing is downloaded. At start Nier downloads the image
(about 1 GB, 2.6 GB on disk) if it is missing and 4 GB are free; back to `off`, it removes it only if it downloaded it. The
browser runs under Playwright's seccomp profile, `mods/capture/seccomp.json` (Apache 2.0, licence beside it). What it does:
[captures](use-cases/captures.md).

## Commands run with `nier run`

On Linux, `nier run -- <command>` behaves as `<command>` does: output, exit code or signal, signals, terminal and folder. On macOS and Windows it runs the command and records no figure of its group yet. Known limits:

- The command runs in a control group of its own, beside its caller's. A memory or processor limit set on the caller's group no longer applies to it, and freezing that group does not freeze it.
- Without a user systemd (a login or ssh session, a system service, a container) there is no such group: only processor time is measured, and killing `nier run` with SIGKILL ends only the direct child.
- A signal sent to the whole process group by a program, not typed at a terminal, reaches the command twice: once from its sender, once passed on by `nier run`.
- SIGSTOP sent to `nier run` alone does not stop the command: it cannot be caught.
- A command that stops itself stops `nier run` too. Continuing the command alone (`kill -CONT` on its pid) leaves `nier run` stopped; continuing the process group, as `fg` and `bg` do, resumes both.

## Permissions

`NIER_PERMISSION_JUDGE` says who answers the permission requests of Claude Code:

- `nier` (default): the request waits in Nier until you answer. New topics start in Claude Code's `auto` mode.
- `external`: another tool installed in Claude Code answers, through its own `PermissionRequest` hook. Nier keeps only the
  question forms, and new topics start in `default` mode.

Any other value stops Nier at start. "Allow always" is remembered for the topic, never written to your own Claude Code
settings. See and remove these rules with `/permissions`.

Codex, Antigravity and pi approve every action themselves, whatever this setting says.

`NIER_POLKIT_AGENT=1` or `0` overrides the detection of the desktop's password window, which scripts run as root need.

## Usage meter

Without a source, the Stats page and `/cost` work from what the engine itself reports, and the header shows Claude's own
limits as its status line gives them in Nier conversations, and OpenAI's as a ChatGPT sign-in gives them to Codex. With a
subscription the page splits the weekly limit by topic (an estimate) and, once you type your plan's monthly price in
Settings, shows it in money; with a Claude API key it shows Claude Code's own cost figure; otherwise it counts tokens. Nier still keeps idle Claude Code conversations warm in the provider's cache,
from the plan limits Claude Code reports (Pro, Max and Ultra): for two hours at most, and only when the cache lives one hour,
both limit windows are under 80%, the reading is less than an hour old, and the warm-ups of the last 7 days cost under 2% of
Claude Code's own turns (tokens weighted by list price), so a new install earns its first ones. Unticking the start-up option
"Keep conversations warm" stops warm-ups, with or without a source.
`NIER_USAGE` names the source; without its address, Nier does not start.

| `NIER_USAGE` | Address | Key |
| --- | --- | --- |
| `meter` | `NIER_METER_URL` | file `NIER_METER_KEY`, default `~/.config/nier/meter-key` |
| `ccflare` | `NIER_CCFLARE_URL` | `NIER_CCFLARE_KEY_COMMAND`, a command that prints it, or `NIER_CCFLARE_KEY_FILE`, a file only you can read (`chmod 600`); one of the two |

`meter` is a proxy that reports your usage: `/api/statusline`, `/api/agent/ledger`, `/api/agent/usage/sessions`,
`/api/agent/usage/route`, `/api/agent/usage/totals` and `/api/agent/accounts` (Codex and Gemini accounts, paused ones). Antigravity conversations also go through it. The accounts shown are those
of the ledger and of the status line together; one the status line's account list leaves out is shown as not serving.

`ccflare` reads a ccflare proxy: your limits and usage from `/api/me/bar` and `/api/me/usage`, conversation costs from
`/api/conversations/list` and `/api/requests/list`.

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_RATE_LIMITS` | limits file used when `meter` gives none | `~/.claude/claude-rate-limits.json` |
| `NIER_WARM_DIR` | folder where Nier asks the bundled plug-in to keep a conversation warm | `cache-keepalive-fork` in the runtime folder |

What the pages show: [stats](use-cases/stats.md), [accounts](use-cases/accounts.md).

## Addresses and folders

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_HTTP` | address of the server, also read by the desktop app | `127.0.0.1:7340` |
| `NIER_HTTP_EXTRA` | more addresses (`host:port`, several separated by commas), for a proxy or `tailscale serve`: the app without the agent API and sign-in | none |
| `NIER_HOOK_PORT` | port that serves webhooks from outside and nothing else, on `127.0.0.1`; open only while an outside address is set in the [Listeners](use-cases/listeners.md) window. Lead your tunnel or proxy there, never to the port of `NIER_HTTP` | `7343` |
| `NIER_PHONE_URL` | the `https://` address a phone reaches Nier at, written in the pairing QR code (`https://desk.example.ts.net`); turns phone access on; a phone is then added in Settings, Phones. Not ready to use: it has not been tried with a real phone yet ([phones](use-cases/phone.md)) | phone access is off: no phone pairs or connects and no phone key is read; the computer can still list and remove phones |
| `NIER_SOCKET` | socket the agents use | `nier/nier.sock` in the runtime folder |
| `NIER_DB` | database | `~/.local/share/nier/nier.db` |
| `NIER_TOPICS` | topic folders | `~/.local/share/nier/topics` |
| `NIER_SCRATCH` | work folders | `~/.cache/nier/topics` |
| `NIER_REPOS` | shared repository clones | `~/.cache/nier/repos` |
| `NIER_WORKERS_DIR` | files of running agents | `workers` next to the database |
| `NIER_WEB_DIR` | web files to serve | `web/` next to the program, else `client/dist` |
| `NIER_CLIENT_TOKEN` | the app's access key | `~/.local/state/nier/client-token` |
| `NIER_CLIENT_BIN` | program the desktop app watches to relaunch itself after an update | the `nier-client` launcher |
| `NIER_UPDATE_URL` | address of the releases | written by the installer; unset turns updates off |
| `NIER_UPDATE_DIR` | where releases are unpacked | `~/.local/lib/nier` |

The desktop app takes its address from `NIER_HTTP`, then from `~/.config/nier/client.json` (`{"http": "127.0.0.1:7341"}`),
then the default. It may only reach ports 7340 and 7341; another port needs a new build.

## History

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_PRIVATE_PATHS` | file of paths whose contents are never stored ([setup](setup.md#bring-in-your-earlier-terminal-sessions)) | `~/.config/nier/private-paths.txt` |
| `NIER_CLAUDE_PROJECTS` | Claude Code sessions | `~/.claude/projects` |
| `NIER_CLAUDE_JSON` | Claude Code file that lists trusted folders | `~/.claude.json` |
| `NIER_CODEX_SESSIONS` | list of Codex session folders | `~/.codex/sessions` and `~/.codex/archived_sessions` |
| `NIER_PI_SESSIONS` | pi sessions | `~/.pi/agent/sessions` |
| `NIER_AGENT_RESUME_MIRRORS` | file naming sessions that are copies of others, so they are not imported twice | `~/.local/state/agent-resume/mirrors.json` |

## Documents and older folders

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_READER_REPOS` | repositories the reader shows, `name=path:kind` separated by commas. Kind `docs`: a folder with `topics/*.md`. Kind `nier`: `AGENTS.md`, `guidelines/`, `skills/`, `tools/`. Kind `packages`: one folder per skill package, with a `package.yaml` (`label`, `description`, `category`, `audience`, `tools`, `requires`), `README.md`, `instructions.md` and `skills/`. See [reader](use-cases/reader.md) | none |
| `NIER_DOCS_REPOS` | list of repositories whose to-do lines can be imported and whose pages a topic can link to | none |
| `NIER_TODO_OWNER` | whose lines the import takes, besides shared ones and those without an owner | your user name |
| `NIER_LEGACY_ISSUES` | folder of older topics that `nier migrate` moves ([migrate](use-cases/migrate.md)) | none: `nier migrate` stops |
| `NIER_DOCS_OTHER_HOSTS` | names of your other computers, separated by commas; `nier migrate docs` leaves their lines to you | none |

## Cleanup

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_SCRATCH_SWEEP` | `off` stops the daily removal of finished worktrees and old build folders | on |
| `NIER_SORT_WEEKLY` | `1` proposes every week which topics to archive or merge | off |
| `NIER_LOG_DAYS` | days Nier keeps its own logs | `14` |

What is removed and when: [upkeep](architecture.md#upkeep).

## Sign-in, errors and logs

These connect Nier to services you run. All are off by default.

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_SSO_URL` | single sign-on service for a browser (`/auth/sso`) | none: sign-in fails |
| `NIER_SIGNIN_USER` | the one user allowed to sign in | none: refused |
| `NIER_ERRORS_DSN` | file holding the address (DSN) of an error tracker that speaks the Sentry protocol | `~/.config/nier/errors-dsn`; without the file, errors stay in the local log |
| `NIER_LOGS_URL` | log agent that receives Nier's logs at `/api/v1/logs`; used only when a DSN exists | none: logs stay local |

Logs hold ids, counts and durations, never messages, paths or commands. Rules: [app logs](use-cases/app-logs.md).

## Phone copy

A read-only copy of your topics on a server you own, to read from a phone. Linux only. It leaves out private topics
and replaces the contents of tool calls and permissions with `[private]`. **Your messages and the agents' replies are in it**:
put it behind a proxy with its own sign-in.

On your computer:

1. Create `~/.config/nier/mirror.json`: `{"host": "<ssh host>", "path": "/srv/nier-mirror"}`. The ssh user must have uid 1000.
2. Run `nier mirror push`. It needs `ssh` and `rsync`.
3. Run the installer again: it turns on `nier-mirror-push.timer`, which sends changes every 2 minutes.

Only one push runs at a time: the timer skips its turn while another push runs, `nier mirror push --force` waits for it to end.

On the server, run the image built by the [Dockerfile](../Dockerfile), with the folder mounted at `/srv/nier-mirror`. It
starts `nier serve --mirror` and waits for the first copy. `bin/deploy-mirror` builds the image and sends it through ssh to a
registry on the server's port 5000. It expects a compose service and container named `nier-mirror` on a Docker network named
`proxy`, and puts the previous image back if the new one does not answer.

| Variable | Meaning | Default |
| --- | --- | --- |
| `NIER_MIRROR_CONFIG` | the file of step 1 | `~/.config/nier/mirror.json` |
| `NIER_MIRROR_HOST_LABEL` | name of your computer in the "offline" banner | "the main computer" |
| `NIER_MIRROR_STATE` | what was last sent; the lock of a running push sits beside it, with `.lock` added | `~/.local/state/nier/mirror-state` |
| `NIER_MIRROR_TMP` | where the copy is prepared | `nier-mirror` in the runtime folder, else `~/.cache/nier/mirror` |
| `NIER_GATE_SECRET` | secret the proxy sends in `X-Nier-Gate`; such a request can only read | none |
| `NIER_GATE_SECRET_FILE` | file holding that secret, when the variable is unset | `~/.config/nier/gate-secret` |
| `NIER_MIRROR_SERVER`, `NIER_MIRROR_URL`, `NIER_MIRROR_STACK` | for `bin/deploy-mirror`, from your shell: ssh host, public address, path of the compose file on the host | required |

With `NIER_HTTP_EXTRA` and the same secret, the proxy can also show the live Nier when your computer is reachable.

## Variables Nier sets itself

Agents receive `NIER_SOCKET`, `NIER_WORKER_TOKEN`, `NIER_AGENT_KEY` and, for Claude Code, `NIER_URL`. Do not put them in
`nier.env`, except `NIER_SOCKET` to move the socket. The bundled item-triage skill also reads `NIER_AGENT_CLIENT`, the path of
another agent API client.

Variables for building and testing are in [Development](development.md#variables).
