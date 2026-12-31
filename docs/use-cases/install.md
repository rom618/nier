# Install from a release

A machine that does not build Nier itself runs `install.sh`: it downloads the release, links the
systemd units, writes `nier.env`, trusts the Nier folders in Claude Code, and optionally adds the
desktop launcher and the MCP server. Running it again changes nothing that is already right. After
the first install, versions change through `nier update apply` or the Update button.
`install.sh uninstall` takes the program and its caches away again and keeps your data.
On Windows `install.ps1` downloads the release and `nier setup` does the rest (UC-install-19 and
following; [setup](../setup.md#windows)).

## Stories

- As the user, I want one command to set up a new machine, so that I do not follow a README by hand.
- As the user, I want a second run to change nothing when everything is already right, so that I can
  run it any time to check or repair.
- As the user, I want `--dry-run` to show what would change, so that I can look before it touches the
  system.
- As the user, I want my own files saved before they are replaced, so that nothing I wrote is lost.
- As an agent, I want every question answerable by a flag or a variable, so that it runs without a
  terminal.
- As the user, I want one command to remove Nier, so that nothing keeps running and my topics are
  still there if I install it again.

## Use cases

- UC-install-1 New machine: with `claude`, `~/.claude.json`, tmux and curl present, the release is
  downloaded (or `--tarball`), its sha256 checked, unpacked to `releases/<build>` and `current`
  switched to it; `~/.local/bin/nier` and `nier-client` link to it; `nier.env` is written in 0600
  with `NIER_UPDATE_URL` and the settings given as environment variables; the five units are links to `current/deploy`, then
  `daemon-reload` and `enable --now` for `nier-tmux`, `nier` and `nier-health.timer`; the two Nier
  folders are trusted; the launcher, the icons and the MCP server are added; `/api/health` answers.
- UC-install-2 Second run: nothing is written and no `systemctl` call changes anything; the
  update channel, the keys, the launcher and the MCP server are read from the machine,
  so no question is asked.
- UC-install-3 Dry run: the checks and the download run, every change is printed as `would: ...`,
  the file tree is identical afterwards, and the last line is `dry run, nothing changed`. Without
  `--yes` and without a terminal the script stops and says to use `bash <(curl ...)` or `--yes`.
- UC-install-4 Units: a unit that is a copy identical to the release becomes a link with no backup;
  a broken link or a link into an old release is replaced; a different copy is saved under
  `~/.local/state/nier/install-backup/<time>/` and replaced, with a note about drop-ins; one
  `daemon-reload` follows; units that are not Nier's are never touched.
- UC-install-5 `nier.env`: only `NIER_UPDATE_URL` and the settings given as variables are added, when
  the file does not have them; a value already there stays, with a note when the variable differs;
  other lines, comments and order stay; the previous file is saved first; values are never printed.
  An empty `NIER_UPDATE_URL=` line means updates are off and is kept: nothing asks for a newer
  version, a new install needs `--tarball` or `--channel`, and `--channel` turns updates back on.
- UC-install-31 A build with its own updates: a release with a file `UPDATE_URL` (an address, or
  `off`), beside `install.sh` or in the installed `current`, gives `NIER_UPDATE_URL` that address, or
  an empty value, instead of the public channel, with no channel question. With `off` a new install
  needs `--tarball`.
- UC-install-32 Such a build refuses `--channel` before writing anything: `this build has its own
  update address`.
- UC-install-33 A `NIER_UPDATE_URL` line already in `nier.env` wins over the file, also when the
  public `install.sh` runs over an installed build that has it. On Windows `nier setup install`
  reads the file in the release, and `--update-url` wins over it.
- UC-install-18 Usage source: none by default. Giving the address of a usage service, and its key
  when it wants one, sets `NIER_USAGE`; when a part is missing the source stays off and a note names
  the part. A `nier.env` that names a source without its address or key, which stops Nier at start, is
  repaired by running the installer again (`NIER_USAGE=` is written empty, `note: changed KEY`).
- UC-install-6 Vital prerequisite missing: no `claude` in the unit's `PATH` (or only outside it),
  no `~/.claude.json`, glibc older than 2.39, no user systemd session: the script stops before
  writing anything and prints the fix.
- UC-install-7 Source build: when `~/.local/bin/nier` is not the release link, nothing changes unless
  `--switch-from-source` is given (or the question is answered yes).
- UC-install-8 Wrong sha256: nothing is unpacked or written, the temporary folder is removed, the
  exit code is 1.
- UC-install-9 A trusted parent folder is enough: when a parent of each Nier folder is already
  trusted, `nier migrate trust` is not run. Claude Code running: `nier migrate trust` refuses; the rest is installed, a note gives
  the command to run once Claude Code is closed, and the next run adds the trust.
- UC-install-24 Uninstall: `install.sh uninstall` stops and disables the units that are links into
  `~/.local/lib/nier` (the mirror push included), removes those links, the launcher with the
  installer's marker, the icons and `~/.local/bin` links that lead into the folder, the user-scope
  MCP server that runs `~/.local/bin/nier`, the desktop window's folders (`app.nier.client` in
  `~/.local/share`, `~/.cache` and `~/.config`), then the folder. `nier.env` and the data folders stay.
  The last line says what is kept and where. A second run changes nothing and exits 0.
- UC-install-25 Programs running from `~/.local/lib/nier` (the desktop window, `nier mcp`) are
  ended; no other program is. `uninstall --dry-run` prints `would: ...` and changes nothing.
- UC-install-26 Uninstall and what is not the installer's: a launcher without the marker, a file or
  a link that leads elsewhere and an MCP server with another command stay, with a note.
- UC-install-27 Uninstall on a source build: no service is stopped and its MCP server stays.
- UC-install-28 Uninstall during an update (`update-state.json` `running` for less than 15 minutes):
  it stops with `an update is running` and changes nothing.
- UC-install-29 Uninstall refuses a `NIER_UPDATE_DIR` that is relative, holds the home folder or
  holds no release, before changing anything.
- UC-install-30 Uninstall removes the copy of the program that the server made in
  `~/.cache/nier/bin`, and the whole of `~/.cache/nier` when no file is left in it: a work folder or
  a repository clone that holds a file stays, it may hold work found nowhere else. It then names each
  thing it leaves that exists, one `left:` line each: the cache, the copies of `~/.claude.json`.

## Windows

- UC-install-19 New machine: `install.ps1` downloads the archive, checks its sha256, unpacks it and
  runs `nier setup install`, which installs the release under `.local\lib\nier`, writes `nier.cmd`,
  adds `.local\bin` to the user's `PATH`, adds the Settings > Apps entry, the Start menu shortcut
  and the start at login, writes `NIER_UPDATE_URL`, trusts the Nier folders, registers the MCP
  server, starts Nier and waits for `/api/health`.
- UC-install-34 Desktop notifications: setup registers Nier's app id for Windows
  (`HKCU\Software\Classes\AppUserModelId\app.nier.client`), and so does the server when it starts
  in an installation that lacks it, after an update from the app for instance. Uninstall removes it.
  Both do the same for the `nier:` protocol (`HKCU\Software\Classes\nier`), which a click on a
  notification goes through; a `nier` key that starts another program, of the user or of the whole
  machine, is left as it is, with a note from setup.
- UC-install-20 Second run: nothing changes. `--dry-run` prints `would: ...` and writes nothing.
  Something of the same name that is not Nier's (command, shortcut, login entry, MCP server) is
  left as it is, with a note.
- UC-install-21 No `claude.exe`: the rest is installed and a note says to install Claude Code, sign
  in and run `nier setup install` again. Claude Code running: the folders are not trusted, with the
  same advice.
- UC-install-22 Wrong sha256: nothing is installed.
- UC-install-23 Uninstall (Settings > Apps or `nier setup uninstall`): Nier and its agents' terminals
  are stopped and what install added is removed, with the desktop client's web view data
  (`%LOCALAPPDATA%\app.nier.client`), the copy of the program in `.cache\nier\bin` and, when no
  file is left in it, `.cache\nier`. The data folders stay and the last line says which; `--purge`
  removes them.
  A program still running from a release stops the removal of the programs, with its folder named.


## Mac

For Apple silicon and macOS 13 or later, with `tmux` (`brew install tmux`) and Claude Code. No
release is published for the Mac yet.

    curl -fsSL https://github.com/rom618/nier/releases/download/latest-macos/install-macos.sh | bash

What no person has tried yet: [on a Mac](../mac.md).

### What macOS says

Nier has no Apple signature and is not notarised, so Apple has checked nothing of it.

- **With the line above**, no warning is expected: macOS examines the files that carry its
  quarantine mark, and `curl` sets none. Apple's guides say nothing about downloads made in the
  Terminal, and this has not been tried on a Mac.
- **With files downloaded by a web browser**, they are marked, and macOS refuses to run the program
  the first time, with a message like *"Apple cannot check 'nier' for malicious software"* (the
  words change with the version of macOS). To allow it, as
  [Apple describes](https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unknown-developer-mh40616/mac)
  ([also](https://support.apple.com/en-us/102445)):
  1. Click **Done**, not **Move to Trash**.
  2. Apple menu, **System Settings**, **Privacy & Security**; scroll down to **Security**.
  3. Click **Open Anyway**. The button stays about an hour after the refused attempt.
  4. Type your login password, then **OK**, and run the command again.

  This is asked once for each program it refuses (`nier`, then the Nier application). Apple warns
  that overriding this protection is the most common way a Mac gets infected: do it only for files
  taken from Nier's own releases.

### Use cases

- UC-install-35 New machine: `install-macos.sh` checks the Mac and the sha256 and runs
  `nier setup install`, which installs the release under `~/.local/lib/nier`, links
  `~/.local/bin/nier`, puts `Nier.app` in `~/Applications`, writes `NIER_UPDATE_URL`, trusts the
  Nier folders, registers the MCP server, writes the launchd agents (server, terminals, update),
  starts them and waits for `/api/health`.
- UC-install-36 Second run: `nothing to change`. `--dry-run` prints `would: ...` and writes nothing.
  A command, an application or an MCP server of the same name that is not Nier's is left as it is,
  with a note.
- UC-install-37 Missing `tmux` or `claude`, or `~/.local/bin` not on the `PATH`: one line says what,
  the rest is installed, and no shell file is edited. Without `tmux` no agent can run: install it
  and run `nier setup install` again.
- UC-install-38 Uninstall (`nier setup uninstall`): the agents stop, the agents' terminals end, and
  what install added is removed; the data folders stay. `--purge` removes them, with what the
  application's web view kept.
- UC-install-39 An update replaces `Nier.app` whole, only where it is installed; a return to the
  previous build puts its application back.
