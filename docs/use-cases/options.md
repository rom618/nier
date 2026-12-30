# Start-up options

The optional parts of Nier are one checklist, shown in the app at first start and when a new option
arrives, and from Settings at any time. The server holds the list and the choices
(`GET /api/options`, `PUT /api/options/{id}`).

Every row switches what it names, and its help line says when: at once, or for new conversations.
Until a choice is saved, the computer does what it did before.

- Automatic items, Keep conversations warm: the server reads the choice.
- Usage bar and Stats: unticked, the app shows neither. A usage source in the configuration
  (`NIER_USAGE`) keeps them on.
- Codex, Antigravity, pi: unticked, the engine is not offered for new conversations; those running
  on it go on. An engine that is not installed is greyed, with where to get it.
- Desktop notifications: the desktop app's own setting.

A row that cannot be switched on this computer is greyed with its reason: not installed, set by the
configuration, or desktop app only. The form does not open by itself with fewer than two rows to
choose.

## Stories

- As a new user, I want to choose the optional parts before my first conversation.
- As a user who updates, I want to be asked only when there is something new, and to keep my choices.
- As a user, I want to leave the form without anything changing.

## Use cases

- UC-options-1 First start: no option has been seen; the whole list opens in its own window over
  the app, each box at the computer's real state, nothing marked "new"; confirming saves and it is
  not asked again.
- UC-options-2 New option: some were seen and some not; the unseen ones are on top, marked "new";
  the others keep their choice; only the new and the changed are sent.
- UC-options-3 Nothing new: every option has been seen, no window opens.
- UC-options-4 Leaving: Cancel, Escape or q change no option; what was shown counts as seen, so the window
  opens again only for a new option. The button says "Done" when nothing changes, else "Save 2 changes".
- UC-options-5 Keyboard: up and down move, Space or Enter tick, a all, n none, d defaults,
  i save, q leave; the highlighted row's description shows below the list.
- UC-options-6 Save refused: the window stays with its choices and the server's message.
- UC-options-7 Settings: "Options" opens the same window; a list that cannot be read offers Retry.
- UC-options-8 Greyed row: it cannot be ticked; confirming only marks it as seen.
- UC-options-9 Phone: a phone-sized window has the form with its buttons always in view. A paired phone gets
  no window and no Options entry: the choices belong to the computer.
- UC-options-11 Usage unticked: the usage bar and Stats are gone at once, and back once ticked.
- UC-options-12 Engine unticked: it is not offered for a new topic or thread.
- UC-options-13 Fewer than two choices: the form does not open by itself.
- UC-options-10 Mirror: a read-only view neither opens the window nor shows it in Settings.
- UC-options-14 Opening by itself: it waits, as the question forms do, for 10 seconds without typing
  in the message box; until a click in the window, letters do nothing (arrows, Space and Escape do).
