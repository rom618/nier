# Development

## Build from source

Needed: a stable Rust toolchain, Node.js 24, and for the desktop app the WebKitGTK development packages (on Ubuntu:
`libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf build-essential`).

```bash
cargo build --release -p nier
cd client
npm ci
npm run build                          # web files
npm run tauri build -- --no-bundle     # desktop app
```

Do not build the desktop app with plain `cargo build`: the result has no interface in it.

To run Nier from your build, at the root of the repository:

```bash
bin/install-server                     # copies the server, web files, units and plug-ins to ~/.local/lib/nier
bin/install-client                     # copies the desktop app; open windows relaunch themselves
for u in nier-tmux.service nier.service nier-health.service nier-health.timer; do
  systemctl --user link ~/.local/lib/nier/units/$u
done
systemctl --user enable --now nier-tmux.service nier.service nier-health.timer
```

After a later build, run `bin/install-server` and `systemctl --user restart nier`. The running Nier never reads the
checkout. To go back, point `~/.local/lib/nier/current` at an older folder of `releases/` and restart. Leave
`NIER_UPDATE_URL` unset on such a computer.

## Work on the code

```bash
cargo run -p nier -- serve             # http://127.0.0.1:7340, uses your real data
```

To work on the interface with invented data and no agent, in `client/`, in two terminals:

```bash
npm run fake                                         # server with invented data, port 7341
VITE_API_TARGET=http://127.0.0.1:7341 npm run dev
```

In a new git worktree, `bin/seed-target <worktree>` copies the compiled dependencies so that the first build is short.
The client has its own guide, [client/README.md](../client/README.md), and its look is described in
[client/DESIGN.md](../client/DESIGN.md).

Code, tests, documentation and commits are written in English. French stands only in `client/src/lang/fr/` and in the marked
cases Nier must recognise. The window writes its sentences with `t("English sentence")`, the French line goes in that folder.

To add a language, in `client/`:

```bash
npm run lang -- new de      # writes src/lang/de/, each line "English": "", and lists it in Settings
npm run lang -- check de    # what is not filled in, lost a {value} or a tag, or is no longer used
```

Fill the right-hand side in any editor. The build refuses a missing line, the tests refuse an empty one.

## Tests

| Command | Checks |
| --- | --- |
| `cargo test -p nier --test <name>` | one server test file; `cargo test` runs all of them |
| `npm run check`, `npm test`, `npm run lint:colors` | client types, logic, colours only through tokens |
| `npm run e2e` | the client in a browser, against invented data |
| `npm run e2e:live -- <spec>` | a real Nier with real Haiku agents: uses your Claude plan |
| `bin/test-check-public` | the check against publishing private details |

The `npm` commands run in `client/`. Server tests use temporary folders and a stand-in for the agents.

The live tests use an instance of their own on port 7349, with its data in `~/.cache/nier-test`. Build the release binary and
run `deploy/test-instance.sh trust` once; `start`, `stop` and `key` are its other commands. If a managed policy on your computer
answers permissions, set `NIER_PERMISSION_JUDGE=external`.

These tests talk to real services, use your quota and run only when asked for:

```bash
TMUX_TMPDIR=<private folder> NIER_CODEX_LIVE_DIR=<scratch folder> cargo test -p nier --test codex_live -- --ignored --nocapture
TMUX_TMPDIR=<private folder> NIER_AGY_LIVE_DIR=<scratch folder> cargo test -p nier --test agy_live -- --ignored --nocapture
```

Run the first after a Codex upgrade.

### Tests that protect the structure

They live in `crates/nier/tests/` and most hold sorted tables of known exceptions. A new exception fails, and so does an entry
that is no longer true: lower or delete the line in the same commit, never raise it.

| Test | Rule |
| --- | --- |
| `layers.rs` | who may call whom; SQL only in `db/` |
| `size_ratchet.rs` | files under 600 lines, functions under 80 |
| `engine_names.rs`, `engine_conformance.rs` | agent names only in `engine/`; each agent keeps the shared contract |
| `unwraps.rs`, `helpers_once.rs` | no new `unwrap`; text helpers in one place |
| `readonly.rs` | reading never writes |

`cargo test -p nier --test <name> -- --nocapture` prints the current table.

### Generated files

Never edit these by hand. A test fails when they are out of date.

| File | Regenerate with |
| --- | --- |
| `api.yaml` | `UPDATE_API_YAML=1 cargo test -p nier --test api_yaml` |
| `api-agent.yaml` | `UPDATE_API_AGENT_YAML=1 cargo test -p nier --test api_agent_yaml` |
| `client/src/api/schema.gen.ts` | `UPDATE_SCHEMA_TS=1 cargo test -p nier --test schema_ts` |

When a change breaks older clients, raise `API_VERSION` in `crates/nier/src/lib.rs` and `CLIENT_API` in
`client/src/logic/update.ts` together.

### Recorded forms

Nier replaces Claude Code's own dialogs, so it depends on how they work. Real ones are recorded in
`crates/nier/tests/fixtures/forms/` with the Claude Code version, and replayed by `forms_recorded.rs`. In `client/`:

- `npm run forms:record` records permissions and questions on the test instance;
- `npm run forms:keys` records Claude Code's own dialogs and keys;
- `npm run forms:interrupt` records how a refused form reads a pasted message;
- `npm run forms:check` records again and compares.

`deploy/nier-forms-check.timer` can run the check daily when Claude Code changes. It is not installed by default. Set
`NIER_CHECKOUT` in `~/.config/nier/forms-check.env` to a clone used for nothing else. When all is well it **commits the new
recordings and pushes them to `main`**, so it is for maintainers. Rules: [forms](use-cases/forms.md).

## Releases

Each push to `main` publishes the rolling releases `latest` (Linux) and `latest-windows`. A tag `vX.Y.Z` publishes a permanent
version; it must match the version in `Cargo.toml`, `client/src-tauri/Cargo.toml`, `client/src-tauri/tauri.conf.json` and
`client/package.json`. The Linux workflow builds and does not run the tests: run them before merging. A Linux release holds
`nier-linux-x86_64.tar.gz`, its `.sha256`, `latest.json` and `install.sh`. Linux arm64 is built on `ubuntu-24.04-arm` and added
to the same release by a later job, as `nier-linux-aarch64.tar.gz`, its `.sha256` and `latest-aarch64.json`: the x86_64 files
never wait for it.

## Before a pull request

1. Describe the expected behaviour in [use-cases](use-cases/) when it changes, and add a test for it.
2. Run the tests of what you touched.
3. Keep real names, addresses, home folders and conversations out of code, tests, pictures and commit messages. The CI runs
   `bin/check-public --without-list` on the files and the history. `bin/check-public --help` explains how to add your own list of
   words and run it before each push.

## Variables

| Variable | Used by |
| --- | --- |
| `NIER_BUILD_ID`, `NIER_BUILD_TIME` | the build: version shown in the app; default from git |
| `NIER_BIN` | test instance and live tests: a server built elsewhere |
| `NIER_TEST_DIR`, `NIER_TEST_PORT`, `NIER_TEST_UNIT` | test instance: data folder, port, unit name, to run a second one |
| `NIER_TEST_VITE` | live tests: port of the web page |
| `NIER_FORMS_CHECK_TOPIC` | forms check: topic that receives the item when it fails |
| `NIER_CHECKOUT` | forms check unit: the clone it works in |
| `NIER_AUTO_ITEMS_CASES`, `NIER_AUTO_ITEMS_MODEL`, `NIER_AUTO_ITEMS_RUNS` | evaluation of the reply check (`auto_items_eval.rs`): folder with `cases.json`, model, number of runs |
| `NIER_LIVE_SESSION` | live test of the `meter` usage source: a session id |
| `NIER_CODEX_LIVE_DIR`, `NIER_AGY_LIVE_DIR` | live tests, above |
| `NIER_PRIVATE_NAMES` | `bin/check-public`: your list of words, default `~/.config/nier/private-names.txt` |
| `NIER_TERM_HOST`, `NIER_SETUP_REGISTRY`, `NIER_TEST_CONPTY` | Windows tests: another terminal host, another registry key, the console files of `.github/ci/conpty.ps1` |
| `VITE_API_TARGET`, `E2E_PORT`, `FAKE_AUTO` | client: server address, port of the browser tests, `0` stops the invented agent |

`NIER_HELPER*`, `NIER_TEST_SCRIPT`, `NIER_TEST_FEED`, `NIER_TEST_SECRET`, `NIER_TEST_SERVER_SECRET`, `NIER_EXTRA`, `NIER_SCRIPT`,
`NIER_SCRIPT_ARGUMENT` and `NIER_GONE` pass values between Nier's own processes or tests on Windows. There is nothing to set.
