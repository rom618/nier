# Everything Nier does

One line per feature, each with the page that describes its exact behaviour. *Claude Code* after a line means that the
other agents do not have it. The keys are also in the app: press `?` in an empty message box.

## See who needs you

- **A place for every topic.** Up to 20 numbered places in the header show who works, who waits and who is done. [Attention](use-cases/attention.md)
- **How long each one has waited**, so you can answer the oldest first. [Attention](use-cases/attention.md)
- **Notifications** when an agent is stuck on you or a reply has waited 5, 10 or 30 minutes; a click opens the topic. [Attention](use-cases/attention.md)
- **Go through them.** One button walks you from one waiting conversation to the next, then back to where you were. [Attention](use-cases/attention.md)
- **Jump by key.** `Alt+1` to `Alt+0` open a topic, `Ctrl+1` to `Ctrl+0` choose its place; add `Shift` for the second row. [Places](use-cases/slot-keys.md)
- **Find any topic** with `Ctrl+K`, grouped by who needs you, whose turn it is and who works. [Attention](use-cases/attention.md)
- **No message gets lost.** One the agent never read turns red, with Resend and Edit. [Sending](use-cases/send.md)

## Answer without friction

- **One card for all that blocks a conversation**: questions, permissions, decisions and scripts, one tab each. [Questions](use-cases/permissions.md)
- **Answer from the keyboard**: a number picks, the arrows move, `Ctrl+Enter` sends everything. [Forms](use-cases/forms.md)
- **Your own words** instead of the choices, with files or pasted pictures. [Questions](use-cases/permissions.md)
- **Review several answers** on a last page, and add a note, before they go. [Forms](use-cases/forms.md)
- **Chat about this**: skip the form and talk it over. *Claude Code* [Questions](use-cases/permissions.md)
- **See the change before you allow it**: file edits show as a coloured diff. *Claude Code* [Permissions](use-cases/permissions.md)
- **Allow always, or refuse with a reason** that the agent reads. `/permissions` lists the rules and removes them. *Claude Code* [Permissions](use-cases/permissions.md)
- **Read the plan as a page**, approve it or say what to change. *Claude Code* [Forms](use-cases/forms.md)
- **Forms never cut you off.** A new one waits until you stop typing, and your draft comes back afterwards. [Typing](use-cases/composer.md)
- **Questions buried in a reply** are found and put on your list. `/auto-items off` stops it for a topic. [To-dos](use-cases/todo.md)
- **A list for later**: reminders and checks that block nobody, with what you closed in the last 30 days. [To-dos](use-cases/todo.md)

## Follow the work

- **A task list per conversation**, with progress, kept across restarts and changes of agent. [Tasks](use-cases/tasks.md)
- **A road map per topic**: what is done, what runs, what waits for what, and the choices you made. [Road map](use-cases/roadmap.md)
- **From a step to its conversation** in one click. [Road map](use-cases/roadmap.md)
- **Tasks with a date.** When the day comes, Nier wakes the agent. [To-dos](use-cases/todo.md)
- **Background work in view**: sub-agents and commands, running and finished. *Claude Code* [Background](use-cases/background.md)
- **Send a long command to the background** with `Ctrl+B`, and the agent goes on. *Claude Code* [Background](use-cases/background.md)
- **Pictures of a screen it changed**, taken by a browser in a container. Off until you set `NIER_CAPTURE`. *Linux with Docker* [Captures](use-cases/captures.md)

## Carry on, today or next week

- **Agents outlive the window.** Close it, or restart Nier, and they go on. [Setup](setup.md#services)
- **Quiet conversations restart from a summary**, so the next messages do not carry the whole past. [Back to the full context](use-cases/resume-full.md)
- **The full context back** in one click when the summary is not enough. *Not with pi* [Back to the full context](use-cases/resume-full.md)
- **A lost connection does not end the work**: Nier tells the agent to carry on, when the server answers again or up to three
  times. *Claude Code, pi, agy* [Lost connection](use-cases/background.md#an-answer-cut-by-a-lost-connection)
- **Search every conversation** from `Ctrl+K`, and open the exact message. [History](use-cases/history.md)
- **Agents search them too**: ask "where did we talk about the login bug?" [History](use-cases/history.md)
- **Your earlier terminal sessions** of Claude Code, Codex and pi, searchable in their topics once you turn it on. [History](use-cases/history.md)
- **File loose sessions** into topics: Nier proposes, you accept. [Sorting sessions](use-cases/session-sort.md)

## Write

- **Just type.** Any key goes to the message box. [Typing](use-cases/composer.md)
- **Drafts wait for you** in each conversation; `Ctrl+S` sets a text aside, `Ctrl+Z` brings back what you cleared. [Typing](use-cases/composer.md)
- **Sending is instant**, even while an agent starts. A message that fails stays there, to retry or edit. [Sending](use-cases/send.md)
- **Drop or paste files and pictures**, and name a file of the topic with `@`. [Files](use-cases/topic-files.md)
- **Commands** with `/`: `/compact`, `/clear`, `/model`, `/tasks`, `/roadmap`, `/cost` and more, plus your own skills. [Commands](use-cases/commands.md)
- **Run a shell command** with `!`. *Claude Code* [Typing](use-cases/composer.md)
- **Find again**: `Ctrl+R` in what you wrote, `Ctrl+F` in the conversation, `Alt+Up` for your previous message. [Typing](use-cases/composer.md)
- **Speak now or wait your turn**: messages join the running turn, or wait for its end if you prefer. [Queue](use-cases/queue.md)
- **Interrupt** with `Esc`; your text stays. [Esc and rewind](use-cases/rewind.md)
- **Go back** to an earlier message and take another way. It rewinds the conversation, not the files. [Esc and rewind](use-cases/rewind.md)
- **A side question** with `/btw`, without disturbing the agent. *Claude Code* [Side questions](use-cases/side-question.md)

## Read

- **Code in colour**, with a copy button; diagrams and formulas drawn. [Replies](use-cases/rendering.md)
- **Pictures in the conversation**, with zoom. [Replies](use-cases/rendering.md)
- **Click a file** to read it next to the conversation, web pages included. [Replies](use-cases/rendering.md)
- **Wide view**: click the edge of the conversation to use the whole window. [Wide view](use-cases/wide-chat.md)
- **Your look**: light, dark or automatic, text size, transparency, command details open or folded.

## Choose who works

- **Claude Code, Codex, Antigravity or pi** for each conversation, and change on the way. *Linux; on Windows, Claude Code* [Creating](use-cases/creation.md)
- **Model and effort** per conversation, with how full its memory is. [Model and effort](use-cases/model-effort.md)
- **Your permission mode** per topic, with `Shift+Tab`. *Claude Code* [Permissions](use-cases/permissions.md)
- **Your Claude Code skills and plug-ins** work as usual. *Claude Code* [Commands](use-cases/commands.md)

## Work together

- **Several conversations in one topic**, each with its own agent. [Creating](use-cases/creation.md)
- **Agents write to each other** across topics. [Chat](use-cases/chat.md)
- **Chat** for quick questions; it sends real work to the right topic only when you agree. [Chat](use-cases/chat.md)
- **Scripts wait for your click.** Read it, press Run, follow the output; the agent gets the result. [Scripts](use-cases/scripts.md)
- **Administrator scripts** ask you first, in your system's own window. [Scripts](use-cases/scripts.md)
- **Run again** when a script failed. A script also survives a restart of Nier. [Scripts](use-cases/scripts.md)

## Keep it tidy

- **Split** a topic, by conversation or from a message on. [Proposals](use-cases/proposals.md)
- **Merge, move, rename, archive**, with the history and the files. [Agent changes](use-cases/agent-api.md)
- **See what will change first, undo it after**, as long as nothing newer depends on it. [Agent changes](use-cases/agent-api.md)
- **Let an agent propose** a new topic, a split or a merge; one click does it. [Proposals](use-cases/proposals.md)
- **A warning before a duplicate**: "Similar: ..., use it instead?" [Proposals](use-cases/proposals.md)
- **Ask for it in words**: "merge these two topics", "sort my to-dos". Two skills come with Nier. *Claude Code* [Agent changes](use-cases/agent-api.md)
- **A goal and notes per topic**, which every new agent reads first. [Files](use-cases/topic-files.md)
- **See every rule your agents are told**, turn Nier's habits off, and choose your own coding rules. [Rules](use-cases/rules.md)

## Files and disk

- **A folder per topic**: what you gave, what was made for you, and working files apart. [Files](use-cases/topic-files.md)
- **A Files panel** to drop, preview and open them. [Files](use-cases/topic-files.md)
- **Throwaway files go** 30 days after their last change. [Files](use-cases/topic-files.md)
- **Old Rust build folders and finished Git worktrees go** too; build folders sooner when the disk runs low. [Upkeep](architecture.md#upkeep)
- **A full disk loses no message**: Nier warns you, and keeps the text to send again. [Sending](use-cases/send.md)

## Your computer, your data

- **Install and remove with one command.** Your topics stay when you remove Nier. [Install](use-cases/install.md)
- **English or French**, as your computer is set or as you choose in Settings.
- **Update from Settings.** If the new version does not start, Nier puts the old one back when your data allows it. [Update](use-cases/update.md)
- **Move topics to another computer**, with their history and files. [Export and import](use-cases/topic-export.md)
- **From a terminal**: `nier open` gives a topic's folder, `nier topics --needs-you` lists who waits. [Command](setup.md#the-nier-command)
- **Read on your phone**: a read-only copy on a server you own. *Linux* [Phone copy](configuration.md#phone-copy)
- **Usage** per topic, day and model: with your ordinary sign-in, about what share of your weekly limit each topic took and what it cost (from the plan price you type, or Claude Code's own figure with an API key), else tokens; a connected usage service reports them itself. [Stats](use-cases/stats.md)
- **Agents get their own keys**: what they change through Nier is recorded, and they cannot answer your questions there. [Agent changes](use-cases/agent-api.md)
