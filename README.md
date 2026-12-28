# Nier

**Run all your AI coding agents from one window, and always know which one needs you.**

With one agent, a terminal is fine. With ten, you hunt through tabs that look alike while an agent waits for a yes, and
the one you need has lost the thread. Nier is a desktop app for Linux and Windows that runs Claude Code for you, one
topic per piece of work, and brings you what needs an answer. On Linux it also runs Codex, Gemini and pi.

![Nier with several topics in the header: some working, one waiting for an answer](docs/images/overview.png)

## Why you will want it

**See at a glance who is waiting for you.** Every topic has a numbered place in the header, with its state and how long it
has waited. `Alt+3` opens the third, a notification calls you when an agent is stuck on you, and "Go through them" walks you
from one waiting conversation to the next.

**Know what every agent is working on.** Agents write down each request you make as a task, with how far it got. Send five
things in a row: the list survives a restart, a new session or a week away. Tell an agent to do something on Monday, and
Nier wakes it that day. The road map draws the order, and a click on a step opens the conversation behind it.

![The road map of a topic](docs/images/roadmap.png)

**Come back tomorrow and just carry on.** A topic is one continuous conversation, not a pile of old sessions. `Ctrl+K` searches
everything said in all of them and opens the exact message. You can bring in your earlier terminal sessions too.

**Long conversations that cost less.** Once the provider's cache has gone cold, an agent pays to read its whole conversation
again. Leave a topic for a few hours and Nier restarts it from a summary, so your next messages do not carry everything said
before. If the summary is not enough, one click brings back the full context (not with pi).

**Questions that wait for you, neatly stacked.** Questions, permissions and scripts stack up in one card, each with its own tab:
a key to pick, a key for the next. Write your own answer, attach a file, see a file edit as a diff before you allow it, and
review several answers before they go. Even a question buried in a long reply is found and put on your list.

![A question from an agent, with its choices](docs/images/question.png)

**Claude, Codex and Gemini side by side.** On Linux, pick the agent for each conversation: Claude Code, Codex, Gemini through
Antigravity, or pi. Nier starts each provider's own program, unmodified, and you sign in there with your own account. It never
asks for your password or sign-in token. Each provider's terms still apply, and they can change: use your own account, and do
not share it.

**Files that stay in order.** Each topic has a folder for what you gave and what the agent made, and another for its temporary
work. Throwaway files go after 30 days, and when the disk runs low Nier frees old Rust build folders, which can be rebuilt.

**Tidy topics, without fear.** One topic grew into three? Split it. Opened the same one twice? Merge them. The history moves
along, you see what will change first, and you can undo it as long as nothing new was written there.

**Skills that come with it.** Tell a Claude Code agent "merge these two topics" or "rename them all", and it tidies Nier for you.
Say "sort my to-dos": it closes what is done, hands to agents what they can do, and leaves you what only you can decide. Both
need Python 3.

**And also:** agents go on when you close the window, and carry on after a lost connection (Claude Code). They can ask each
other. Scripts wait for your click and show their output. Diagrams, formulas and pictures show in the conversation. A topic can
move to another computer with its history. **[Everything Nier does](docs/features.md)**

**Coming next:** what each topic costs, day by day and model by model, with your ordinary Claude Code sign-in (today this needs
a usage service of your own); and a queue where heavy work such as builds and test suites waits its turn, so that ten agents at
once do not freeze your machine.

## Nier, the Claude app or Pi Desktop?

All three run several agents at once, show which one is waiting for you, and let you answer permission requests with a click.
They differ here:

| | Nier | [Claude app](https://code.claude.com/docs/en/desktop), Code tab | [Pi Desktop](https://github.com/FaqFirebase/pi-desktop) |
| --- | --- | --- | --- |
| Agents | Claude Code; on Linux also Codex, Antigravity, pi | Claude Code | pi, oh-my-pi |
| Local agents go on after you quit the app | Yes | No | No |
| Review all changes as a diff | No | Yes | Yes |
| Usage shown without extra setup | No | Yes | Yes |
| macOS | No | Yes | Yes (Apple Silicon) |
| Linux | Yes | Beta | Yes |
| Open source | MIT | No | Apache 2.0 |
| You need | Claude Code, signed in | A paid Claude plan* | pi and a model provider |

\* Or an API key or cloud provider, with a separate setup. Checked on 28 December 2026 in each project's public pages and,
for Pi Desktop, its source.

**Take the Claude app** if you use a Mac, want sessions that run in the cloud or that you can steer from your phone, or want an
app made and supported by Anthropic. **Take Pi Desktop** if pi is your main agent, or if you want an editor, a terminal and Git in
the same window. **Take Nier** if you follow many pieces of work for days: each keeps its tasks, its files and one long
conversation, which you can split, merge and undo.

## Install

You need [Claude Code](https://code.claude.com/docs) installed and signed in; Nier uses that account. There is no macOS
version.

### Linux

An x86_64 system with glibc 2.39 or newer (Ubuntu 24.04, for example), systemd, `tmux` and `curl`.

```bash
bash <(curl -fsSL https://github.com/rom618/nier/releases/download/latest/install.sh)
```

The installer asks a few questions, never uses `sudo`, and tells you what is missing. Then open **Nier** from your
applications menu.

### Windows

Windows 10 or 11, 64-bit, no administrator rights. In PowerShell:

```powershell
irm https://github.com/rom618/nier/releases/download/latest-windows/install.ps1 | iex
```

Then open **Nier** from the Start menu. The Windows version is new: see
[what is not proven yet](docs/setup.md#not-yet-proven-on-windows). The programs are not signed, so Windows may warn you.

**First step:** create a topic, name it, and write what you want done. `?` in an empty message box shows the shortcuts.

## Your data

Conversations, topics, files, settings and logs stay on your computer. There is no Nier account and no Nier server.
What leaves it:

- What you write to an agent, and what the agent reads, goes to that agent's provider, as it does in a terminal.
- When a reply ends without a form, Nier asks Claude Haiku, through your Claude Code, whether the reply left a
  question for you. The text of the reply is sent, whichever agent wrote it. `/auto-items off` stops this for a topic.
- Nier asks GitHub whether a newer version exists.
- Error reports, sign-in, a usage meter and a read-only copy for your phone stay off until you set them up.

**Agents act as you.** They run commands with your user's rights. Claude Code asks for permission according to the
mode you choose. Codex, Antigravity and pi run without asking, and Nier says so in the conversation.

## Read more

- [Setup](docs/setup.md): install options, update, backup, uninstall, Windows, the `nier` command
- [Everything Nier does](docs/features.md): every feature, one line each
- [Configuration](docs/configuration.md): every setting, usage meter, permissions, phone copy
- [Architecture](docs/architecture.md): how Nier is built, and the rules the code follows
- [Use cases](docs/use-cases/): the expected behaviour, feature by feature

## Build and contribute

Bug reports and ideas are welcome in [Issues](https://github.com/rom618/nier/issues). To change the code, start with
[Development](docs/development.md): it covers building from source, the tests and what to check before a pull request.

## Licence

[MIT](LICENSE).
