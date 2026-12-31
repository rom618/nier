# Setup

Installing, updating, backing up and removing Nier. For the settings, see [Configuration](configuration.md).

## Linux

Needed: x86_64 or arm64, glibc 2.39 or newer, a systemd user session, `/usr/bin/tmux`, `/usr/bin/curl`, and `claude` installed
and signed in once. The desktop app also needs WebKitGTK 4.1 and the Ayatana app indicator (on Ubuntu:
`libwebkit2gtk-4.1-0 libayatana-appindicator3-1`). The bundled skills need Python 3.

```bash
bash <(curl -fsSL https://github.com/rom618/nier/releases/download/latest/install.sh)
```

Keep the `bash <(...)` form: it leaves the terminal free for the questions. `curl ... | bash` works only with `--yes`.
From a checkout, `./install.sh` does the same; it still downloads the release.

| Option | Effect |
| --- | --- |
| `--yes` | take every default, ask nothing (the form for scripts and agents) |
| `--dry-run` | run the checks and print each change as `would: ...`, change nothing |
| `--channel latest` or `stable` | follow every push to `main` (default), or tagged versions only |
| `--tarball FILE` | install a local archive, with its `.sha256` next to it |
| `--desktop`, `--no-desktop` | add the app menu entry and icons, or not |
| `--mcp`, `--no-mcp` | give Nier's tools to your own Claude Code sessions, or not |
| `--switch-from-source` | move a computer that runs a source build to releases |

A build may name its own updates in a file `UPDATE_URL` at the root of its archive, holding an address or `off`
(`bin/package --update-url`, `package.ps1 -UpdateUrl`). The installer then writes that address, or an empty line for `off`,
in place of the public one, asks no channel question and refuses `--channel`; a `NIER_UPDATE_URL` line already in `nier.env`
stays. `install.sh` reads the file beside itself or in the installed release; `nier setup install` reads it in the release,
and `--update-url` wins over it.

`./install.sh status` shows what is installed, and `./install.sh uninstall` removes it. The usage meter, sign-in,
permission, document and phone copy settings can also be given as environment variables of the same name in front of the
command (`./install.sh --help` lists them).

What the installer does:

1. Downloads the release, checks its sha256 and unpacks it under `~/.local/lib/nier`.
2. Links `~/.local/bin/nier`, and `nier-client` for the desktop app.
3. Writes `~/.config/nier/nier.env`, readable by you only, with the address of the updates and the settings you gave. In a
   file that exists, every value stays as it is.
4. Links and starts the systemd user units.
5. Marks Nier's folders as trusted in Claude Code. Quit Claude Code first, or run `nier migrate trust` later.
6. Adds the app menu entry and the MCP server if you said yes, then waits until Nier answers.

Running it again is safe: what is already right is left alone. A file of yours that differs is first copied to
`~/.local/state/nier/install-backup/<date-time>/`.

Nier stops when you log out. `loginctl enable-linger` keeps it running.

### Services

| Unit | Role |
| --- | --- |
| `nier.service` | the server |
| `nier-tmux.service` | the terminals the agents run in, kept apart so that a restart of Nier does not stop them |
| `nier-health.timer` | checks every 2 minutes that the server answers |
| `nier-update.service` | runs one update |
| `nier-mirror-push.timer` | sends the [phone copy](configuration.md#phone-copy), only when it is configured |

```bash
systemctl --user status nier       # state
systemctl --user restart nier      # restart, agents keep running
systemctl --user stop nier-tmux    # stop every agent
journalctl --user -u nier          # logs
```

## Windows

Windows 10 or 11, 64-bit, for the current user, without administrator rights. First install Claude Code with its native
installer and sign in once. Nier looks for `%USERPROFILE%\.local\bin\claude.exe`; a `.cmd` shim is not used.

```powershell
irm https://github.com/rom618/nier/releases/download/latest-windows/install.ps1 | iex
```

- Git for Windows is optional. With it, Claude Code has its Bash tool and `.sh` scripts run.
- The window needs Microsoft Edge WebView2, part of Windows 11. The installer gives the link when it is missing.
- Python 3 is needed only by the bundled skills.

The script checks the sha256 and runs `nier setup install`, which puts the programs in `%USERPROFILE%\.local\lib\nier`,
adds the `nier` command to your `PATH` (open a new terminal), creates the Start menu entry, the start at login and the
entry in Settings > Apps, trusts Nier's folders in Claude Code, registers the MCP server and starts Nier.

From a downloaded copy, `powershell -ExecutionPolicy Bypass -File .\install.ps1` also takes `-DryRun`, `-NoDesktop`, `-Mcp`,
`-NoMcp`, `-Archive FILE` (with its `.sha256` next to it) and `-Url FEED`.

| To | Run |
| --- | --- |
| start, stop, restart | `nier service start nier`, `nier service stop nier`, `nier service restart nier` |
| see the state | `nier service status`, `nier setup status` |
| read the logs | `%USERPROFILE%\.local\state\nier\logs\serve.log` and `update.log` |

### Differences from Linux

- Claude Code is the only agent, and there is no phone copy.
- Run buttons take `.ps1`, `.cmd`, `.bat`, `.sh` and `.exe` files. A script that needs administrator rights opens the
  Windows prompt; refusing it runs nothing.
- Processes an agent leaves behind end with it.
- While Rust tools run (`cargo`, `rustc`, `rustdoc`, `clippy-driver`, `rust-analyzer`), the cleanup keeps every build folder,
  because Windows does not say where they write.

### Not yet proven on Windows

Nier is tested on Windows Server 2022 and 2025 with a stand-in for Claude Code. The real Claude Code was run there too,
without an account and with invented replies. These points have not been tested:

- signing in, real model replies and model lists;
- a standard account, without administrator rights;
- SmartScreen, Defender and company policies (the programs are not signed);
- start at login, log-off, sleep and wake;
- the look of the window, notifications, and the administrator prompt;
- Windows 10;
- sessions of several days.

## Update

Use Settings > About, or:

```bash
nier update check
nier update apply
```

The update is checked by sha256. If the new version does not come up (it does not answer within a minute, crashes or stays
unhealthy), the previous one is put back, unless the new one has already begun a database step: then it is kept, the update
ends as failed, and Settings says why. Before a new version changes the database, Nier copies it next to it, as
`~/.local/share/nier/nier.db.before-<schema version>-<time>`; the two newest copies are kept.

The three newest releases are kept in `~/.local/lib/nier/releases`. Updates come from the address in `NIER_UPDATE_URL`. When
it is empty, updates are off: `nier update` says so and Settings shows no Update button.

Recognising Claude Code's forms depends on its version. When yours is newer than the one this build was checked with,
Settings says so, and Nier adds an item once a newer build is published.

## Where things are

On Windows, the same folders are under `%USERPROFILE%`.

| Folder | Holds | Back it up |
| --- | --- | --- |
| `~/.local/share/nier` | the database `nier.db`, and `topics/<id>` with the files you exchange with agents | yes |
| `~/.config/nier` | settings and secrets | yes |
| `~/.cache/nier` | the agents' work folders, build output and shared repository clones | no |
| `~/.local/state/nier` | the app's access key, installer backups, logs on Windows | no |
| `~/.local/lib/nier` | the program | no |

A copy of a live database can be unusable, so Nier also writes a consistent one every day in `snapshot/nier.db`, next to the
database. Restore that one if needed. Before a new version changes the database, the old one is kept as
`nier.db.before-<version>-<time>`; the two newest are kept.

### Move topics to another computer

```bash
nier export --topic 12 --topic 15 --out topics.tar    # --with-scratch adds the work folders
nier import topics.tar --dry-run                      # stop Nier on the target first
nier import topics.tar
```

Both computers need the same database version. Importing never overwrites a file, and importing the same archive twice is
refused. Export refuses while an agent of these topics runs, unless you add `--force`. Live agents, unanswered questions,
queued messages, slots, keys and the undo history are not carried over. Rules:
[topic export](use-cases/topic-export.md).

### Bring in your earlier terminal sessions

Nier can show the Claude Code, Codex and pi sessions you ran in a terminal with the topic they belong to, and make them
searchable. It is off until you create `~/.config/nier/private-paths.txt`; Nier then reads new sessions every 10 minutes. The
file lists what must never be stored: one path per line, `#` for comments; it may be empty. Tool contents that touch a listed
path are stored as `[private]`, in imported sessions and in live ones. A file Nier cannot read stops the import.

Without the file, sessions are read only when someone asks for a scan, for example an agent you told to do it, and nothing is
treated as private. Rules: [history](use-cases/history.md).

## Uninstall

Linux, from a terminal outside Nier:

```bash
bash ~/.local/lib/nier/current/install.sh uninstall --dry-run    # look first
bash ~/.local/lib/nier/current/install.sh uninstall
```

Windows: Settings > Apps, or `nier setup uninstall`. On Windows only, adding `--purge` also deletes your data.

Without it, your topics, database, settings and Claude Code conversations stay on both systems; the program, the
desktop window's caches and an empty `~/.cache/nier` go. A `~/.cache/nier` that still holds work folders or repository
clones stays.

## The `nier` command

| Command | Does |
| --- | --- |
| `nier serve` | runs the server; `--mirror` serves a read-only copy |
| `nier topics [--needs-you]` | lists topics, or only those waiting for you |
| `nier open <name> [--create] [--print-path]` | prints the folder of a topic, to work there from a terminal; warns and exits with 3 when an agent is running in it |
| `nier update check`, `nier update apply` | looks for a new version, installs it |
| `nier export`, `nier import` | moves topics between computers, see above |
| `nier agent-key create <name> --scope read` or `write` `[--file PATH] [--force]` | makes a key for the [agent API](use-cases/agent-api.md), by default in `~/.config/nier/agent-key` |
| `nier agent-key list`, `nier agent-key revoke <name>` | lists or revokes these keys |
| `nier migrate trust [--dry-run]` | marks Nier's folders as trusted in Claude Code |
| `nier migrate [--dry-run] [--only <topic>]` | moves folders of an older layout into topics; stop Nier first |
| `nier migrate docs [--dry-run] <repo>...` | rewrites the old paths in documentation repositories; never commits |
| `nier mirror push [--force]` | sends the phone copy now |
| `nier sort propose` | asks an agent to propose how to tidy your topics; nothing changes until you accept |
| `nier dev root-test <topic>` | adds a harmless script item to check the administrator password window |
| `nier setup`, `nier service` | Windows only, see above |

`nier mcp` and `nier hook` are for the agents Nier starts. `nier open` and `nier topics` work from your own terminal and are
refused from an agent's.
