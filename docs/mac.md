# What nobody has tried on a Mac

No release is published for the Mac. Its code is built and tested on GitHub's Mac runners, with a stand-in for Claude Code
and nobody at the screen. No person has ever tried the following.

## The administrator window

Nier asks for administrator rights with the window macOS shows for a script. A runner only proves that the script compiles,
that a script path with spaces, quotes and accents gets through it without the password, and, with a stand-in for the window,
that closing it is told apart from a failure.

- The window itself: what it says, and that the script runs once the password is typed.
- Closing it, pressing Cancel, or typing a wrong password.
- **Touch ID**: whether the window offers it, and whether it works.

## The first opening

Nier has no Apple signature and is not notarised. What [installing](use-cases/install.md#what-macos-says) says macOS does
comes from Apple's guides and has not been seen.

- No warning after the `curl` line.
- The refusal of files downloaded by a web browser, and **Open Anyway**.

## The graphic session

- Start at login, with launchd starting the server, the terminals and the update.
- Logging out, restarting, sleep and wake.
- A second person logged in on the same Mac.
- Requests by macOS to let Nier or an agent read protected folders, such as Desktop or Documents.

## Daily use

- The real Claude Code: signing in, model replies, model lists, the permission questions.
- The window in front of a person: its look, its keys, notifications, dragging files, `nier open`.
- Sessions of several days.
