# Rules

What agents are told is one table, from Settings, Rules: one line per rule, with its order, its
source, its size and its state. The server holds the list and the choices (`GET /api/rules`,
`PUT /api/rules/{id}`). A click on a line shows the text word for word.

| Order | Rules | Box |
|---|---|---|
| 1 | A topic's notes | none: always given to that topic's agents |
| 2 | What Nier needs to work: which rule wins, what it is and its tools, the folders, the task list, your list | none |
| 3 | The rules of the one repository plugged in | yes, none for a company repository |
| 4 | Nier's habits (`mods/nier/`), on for a new install | yes |
| 4 | Coding rules (`mods/dev-rules/`), off until you choose them | yes |

A box applies to the next conversation; running ones keep the text they started with. A phone and a
paired phone read the table and change nothing.

## A rules repository

One per Nier: a git address or a folder, plugged in from the card at the top of the screen, or set
with `NIER_RULES_REPO` (then not changed from the screen). Nier only reads it. Plugging it in is the
agreement: its rules are on, and changes reach the next conversations. A folder is read again at
each new conversation; a git address when Nier starts and once a day. Neither a conversation nor the
screen waits for git: until a first read ends, the card says the rules are not read yet and
conversations start without them. When it cannot be read, or breaks a check, the last text read
stays and the card says why. A full path is read as a folder unless it is a bare git repository.

An agent that can write in a plugged folder changes the rules of the next conversations.

A git address is read with the person's git and ssh set-up, which may never ask for a password. An
address holding a password or a token, or any `?query`, is refused: git's own sign-in is used. So is
`git://`, which anyone on the way can change. A read gives up after
a minute on a server that does not answer, over http and ssh even once Nier has stopped. Nier asks
the server for the listed files only; a server without partial clone sends the whole repository, and
a read over 50 MB of download is refused. Pages read on demand from a git address are kept as long
as a conversation that may have been given them can still go on without a new start: live, resumed
by a message while its cache is warm, or by "Resume full context" after a swap. Those of a folder
are the folder's own.

The only file Nier needs is `nier.json` at the top:

```json
{
  "format": 1,
  "name": "evening",
  "title": "Evening rules",
  "rules": [
    {"id": "tone", "title": "Short answers", "file": "rules/tone.md"},
    {"id": "guides", "title": "Guidelines", "folder": "guidelines", "mode": "on-demand"},
    {"id": "asking", "title": "Questions", "file": "rules/questions.md", "replaces": "nier/questions"},
    {"id": "commits", "title": "Small commits", "text": "One change per commit.", "proposed": "coding"}
  ]
}
```

- A rule is a `file`, a `folder` of markdown pages or a `text`. `mode: on-demand` gives one line per
  page, with its path; a Claude Code worker may read that folder without asking.
- `for`: `main` (default), `subagents`, `chat`. `engines` and `os` narrow where it goes.
- `replaces` names a habit or coding rule of Nier sent instead. What Nier needs cannot be replaced.
- `proposed` puts it in the coding list, off until ticked.
- `"company": true`: no off box. `loaded_by`: engines an organisation's installer already gives these
  texts to; Nier does not send them again. A text identical to another is sent once.
- Check it in the repository's CI: `nier rules check <folder>`.

Refused whole: a file outside the repository (links included), a submodule, hidden characters, more
than 32 KB of text. Only the listed files are read; hooks, scripts and programs are never run. Skills,
settings, roles and options of a repository are not used yet.

`NIER_WORKER_APPEND_PROMPT_FILE` and a repository are refused together: move the text into the
repository.

The files an engine reads by itself (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md` in the home folder) are
listed without a rank: Nier cannot order them.

## Coding rules

Proposed, never imposed. Tick **Coding** in the start-up form, or press **Choose** on the Rules
screen: a list opens with one box per rule and, on a click, the text the agent reads. Nothing is
kept before **Use these rules** (and, from the form, before the form is confirmed).

- A rule goes with what it depends on, and leaves with what depends on it.
- A rule this computer cannot follow is grey, with the reason: screen pictures need
  `NIER_CAPTURE=on`; a model for each job is not available yet.
- A reworded rule keeps the text you accepted and says "new wording", both side by side, until you
  press **Use it**.
- A rule that arrives with an update is asked alone, unticked, only to someone who uses coding rules.
- The rules that are also for sub-agents tell the main agent to put them in the brief of any agent it
  starts: an engine's own sub-agents do not receive Nier's text.
- The Chat conversation does not code and receives none of them.

## Stories

- As a user, I want to know what my agents are told and turn off a habit I do not want.
- As a developer, I want to choose my own coding rules from a proposed list.

## Use cases

- UC-rules-1 One line per rule, the lowest order first; a click shows the text agents read.
- UC-rules-2 What Nier needs has no box; a box is saved at once.
- UC-rules-3 Every column filters with several choices and sorts from its header.
- UC-rules-4 On a phone width: order and rule, its source under the name, no box.
- UC-rules-5 A paired phone reads and cannot change.
- UC-rules-6 The coding list: nothing is sent before "Use these rules"; Back changes nothing.
- UC-rules-7 Coding in the start-up form: ticking it opens the list; cancelling the form keeps nothing.
- UC-rules-8 The repository card: plug in, change, unplug; its rules, what they replace, what changed.
- UC-rules-9 On a phone the repository card has nothing to press.
- UC-rules-10 The company's rules have no box.
- UC-rules-11 The card and the table change by themselves when a read ends.
