# Start-up options

The optional parts of Nier are one checklist, shown in the app at first start and when a new option
arrives, and from Settings at any time. The server holds the list and the choices
(`GET /api/options`, `PUT /api/options/{id}`).

A row can be switched only when something applies the choice: the server says so (`applies`), and
desktop notifications are applied by the desktop app itself. Any other row shows what the computer
does today, greyed, with a short reason. So far the server applies "Keep conversations warm"
only; the other choices it lists cannot be switched yet.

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
- UC-options-4 Leaving: Cancel, Escape or q send nothing; the window opens again at the next start.
- UC-options-5 Keyboard: up and down move, Space or Enter tick, a all, n none, d defaults,
  i install, q leave; the highlighted row's description shows below the list.
- UC-options-6 Save refused: the window stays with its choices and the server's message.
- UC-options-7 Settings: "Options" opens the same window; a list that cannot be read offers Retry.
- UC-options-8 Greyed row: it cannot be ticked; confirming only marks it as seen.
- UC-options-9 Phone: the same window, with its buttons always in view.
- UC-options-10 Mirror: a read-only view neither opens the window nor shows it in Settings.
