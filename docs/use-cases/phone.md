# Phones

A paired phone reads, answers and writes to agents over your Tailscale network. Phones are managed at the computer, in
Settings, Phones. **Not ready to use: nothing here has been tried with a real phone or a real Tailscale.**

Turning access on is done outside the window ([`NIER_HTTP_EXTRA` and `NIER_PHONE_URL`](../configuration.md)): when it
is off, Add a phone shows the steps for the system the server runs on, Linux or Windows. The Windows ones are untried.
A Mac has none: a phone that comes through Tailscale is refused there today.

- A code to scan works once, for 5 minutes; a new one cancels the one before. Closing the window does not cancel it.
- Whoever holds the unlocked phone can make an agent run commands as you. A topic created from a phone starts in
  automatic mode, like the others.
- Remove cuts the phone at once; the agents it started go on.
- A refused phone stays marked until it is removed. To rename a phone, remove it and add it again.
- Tailscale puts the computer's name in a public list: choose a neutral one first.

## Stories

- As a user, I want to add my phone by scanning a code.
- As a user, I want to see my phones and cut one at once.
- As a user on my phone, I want to know why it was not connected.

## Use cases

- UC-phone-1 (e2e) Settings lists each phone with when it was last used and added; a refused one says when and from where.
- UC-phone-2 (e2e) Remove asks once in the row; Keep leaves the phone.
- UC-phone-3 (e2e) A paired phone and a read-only view have no Phones section.
- UC-phone-4 (e2e) Add a phone shows the code, the time left and the warning; New code replaces the code.
- UC-phone-5 (e2e) At 0:00 the code is hidden.
- UC-phone-6 (e2e) With access off, Add a phone shows four steps; Try again shows the code once it is on.
- UC-phone-7 (e2e) The scanned link leaves the address bar at once; the phone is named, then connected.
- UC-phone-8 (e2e) Each refusal of the computer has its sentence.
- UC-phone-9 (e2e) A code that no longer works offers to paste the new link.
- UC-phone-10 (e2e) A link opened while Nier is already open goes to the connect screen.
- UC-phone-11 (e2e) The window that shows the code says which phone connected.
- UC-phone-12 (e2e) With access off, a Windows server shows its own steps; a Mac one says it is not set up there yet.
