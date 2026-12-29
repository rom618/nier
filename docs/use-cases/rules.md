# Rules

What agents are told is one table, from Settings, Rules: one line per rule, with its order, its
source, its size and its state. The server holds the list and the choices (`GET /api/rules`,
`PUT /api/rules/{id}`). A click on a line shows the text word for word.

| Order | Rules | Box |
|---|---|---|
| 1 | A topic's notes | none: always given to that topic's agents |
| 2 | What Nier needs to work: what it is and its tools, the folders, the task list, your list | none |
| 4 | Nier's habits (`mods/nier/`), on for a new install | yes |
| 4 | Coding rules (`mods/dev-rules/`), off until you choose them | yes |

A box applies to the next conversation; running ones keep the text they started with. A phone and a
paired phone read the table and change nothing.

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
