# Model, effort and context

As a user, I want to see and change the model, effort and context use of a worker without leaving
Nier, so that I never type /model into a hidden dialog.

- UC-model-1 (live) Effort high on an idle Haiku topic restarts that conversation on the same session, the status
  says high and it still remembers a word given before.
- UC-model-2 (live) A model switch during a turn applies after it and the next reply's usage names
  the new model.
- UC-model-3 (e2e) The chip shows model, effort and context; choosing high calls the route.
- UC-context-1 (live) The chip shows the same percentage as the status line after the first reply.
- UC-context-2 (unit, live) When a managed policy's status line replaces Nier's (Claude Code runs only one, and the
  managed one wins), the chip still shows Claude Code's own percentage: the bundled plug-in `mods/context` hands it over
  after each model response. The model comes from the transcript, the effort from the conversation, and the cache is warm for
  an hour after that reply (and after each warm-up) like a status would say.
- UC-context-3 (unit, live) That percentage is the one of Claude Code's `/context`: up to where Claude Code compacts, not of
  the model's whole window (50k is 25% of a 200k auto-compact window, also on a 1M model). Nier never works one out: with
  no plug-in, or a Claude Code whose mods API gives no breakdown, the chip shows the tokens alone. Between two reports the last
  figures stay as given; after a summary or a rewind the percentage is unknown until the next one. After a restart of Nier
  it shows the tokens until the next model response.
- Scenario: the percentage turns amber at 80%; the menu has Compact and Clear; "applies after this
  turn" shows when busy. Bypass only in /permissions and this menu.
- UC-model-4 (unit) An engine without `statusline` shows no chip; the menu shows only the parts the engine
  has (cache line with `warming`). A pi conversation takes a model and an effort (`pi --model`, `--thinking`);
  the usage gauge follows the family of the model's provider.
- UC-model-5 (unit) Model and effort belong to a conversation (`POST /api/threads/{id}/model`): two
  conversations of one topic keep their own, and each engine offers its own lists (`GET /api/engines`:
  with `NIER_MODELS_COMMAND` set, Claude Code a fixed list and pi and Codex the list of that command; without it, Claude Code
  and Codex the list each program gives and pi none; cached until `?refresh=true`).
- UC-model-5 (e2e) A conversation that is not on Claude Code shows an engine badge (title: engine, model, effort) in the
  header, the thread list and the topic switcher; the Engine menu lists the engines of `GET /api/engines`
  with an Auto warning for pi and Codex; the model menu is titled with the engine and lists its models and efforts;
  a switch refused while the agent works shows the server's reason in a toast.
- Failure: an effort or model outside the lists of the conversation's engine (Claude Code: low, medium,
  high, xhigh, max and an alias or `claude-...` id) is 400; a model or effort on an engine without the
  capability is 409; a models command failure is 500 on the route and `models_error`
  on the engine.
