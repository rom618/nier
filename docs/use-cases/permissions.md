# Permission prompts and questions

As a user, I want permission prompts and questions to give me what Claude Code does, so that I decide
with full information.

- UC-ask-1 (live) AskUserQuestion shows as a real form with tabs and options and the chosen answers
  reach Claude Code; UC-ask-1b the same at phone width.
- UC-ask-2 (live) "Chat about this" denies the form with the message and the agent answers in the
  chat.
- UC-ask-3 (live) A form answered with the mouse only.
- UC-ask-4 (e2e) A draft typed before a form opens is still in the box once the form is answered:
  the box hides while the form shows and lets go of the focus, so the form's keys (digits, Enter,
  Ctrl+Enter) answer the form instead of typing into or sending the draft (WebKitGTK, the desktop
  app's engine, keeps the focus in a hidden box).
- UC-perm-1 (live) An Edit permission shows the diff; Allow always means the next edit asks nothing.
- UC-perm-2 (live) Deny with a comment: the transcript tool result carries the comment.
- UC-perm-3 (e2e) An edit permission shows a colored diff.
- Scenario: the Allow always label names the rule (domain, command prefix); /permissions lists the
  rules with Remove and the mode.
- Failure: removing a rule restarts an idle worker so it applies; a comment on Allow reaches the
  running turn.
- UC-judge-3 (unit) A pi conversation (the engine is chosen per conversation) always runs in Auto
  whatever the topic's mode, with one notice "pi runs in Auto: nothing checks its commands, neither
  Nier nor the permission judge."; the topic's mode is never changed by an engine, and
  `POST /api/threads/{id}/mode` answers `effective: "auto"` for it.
- UC-judge-4 (unit) `POST /api/threads/{id}/engine` on a conversation with a live idle worker
  restarts it at once (`applies: "now"`), writes a marker "Engine changed: A -> B, resumed from a
  summary", or "resumed from the record (the previous agent wrote no summary)" when none came, and
  the next message starts the new engine; with no worker it answers `next_start` and writes the
  marker "resumes from the record at the next message". It answers 409 "the agent is working; change the engine
  when it is idle" while the agent works or waits for an answer.
- UC-judge-1 (unit) With `NIER_PERMISSION_JUDGE=external` a worker's `PermissionRequest` hook matches
  only `AskUserQuestion`: the external judge answers every tool permission,
  Nier still shows question forms. Default `nier` keeps the hook on every tool.
- UC-judge-2 (unit) With `external`, a new Claude Code topic starts in Default; a topic still in Auto
  keeps its stored mode but its worker starts in Default and the thread shows one notice saying so.
- Failure: an unknown judge stops `nier` at start.
- UC-perm-4 (unit) A permission or form shown before a `nier serve` restart stays open while the
  agent's hook asks again, and the answer given after the restart reaches the agent; the
  reattached worker keeps its agent key.
- UC-perm-7 (unit, live) An answer given before that hook is back (allow, always, deny, a comment, the answers of a form, a
  message written over it) is kept for it and handed over when it asks again, so nothing is asked twice. It is
  tied to that one hook: the same command asked again is a new decision. When the hook does not come back within the 2
  minutes, the answers of a form go to the agent as a message, and a notice says that a permission did not reach it.
- Failure: a permission or form whose agent stopped (its request cancelled, its session dead, or no
  hook back within 2 minutes of a restart) expires: the item closes as `expired`, the thread shows
  a notice naming it and is no longer blocked, and the person can ask the agent to run it again.
- UC-perm-5 (integration) Claude Code gives up on some permissions by itself (a deletion it calls
  dangerous: after 2 minutes) and answers its own call. When the result of that call arrives, the
  prompt expires with a notice, so an Allow that would do nothing is never offered.
- UC-perm-6 (e2e) Links, topic files and item numbers in a question, its options and the text above it
  open like in a message, without picking the option; the images they name show as thumbnails, and so
  do the files attached to the answer. The command of a permission stays exact text.
