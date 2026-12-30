# Chat, the free conversation

As a user, I want a conversation outside any topic for quick questions, that routes real work to the
right topic only when I agree.

- UC-chat-1 (live) A quick question is answered in Chat with no route card.
- UC-chat-2 (live) Topic work gets a "Send to <topic>" card, nothing reaches that topic before the
  click, one click delivers it and its worker answers.
- UC-chat-3 (e2e) `c` (not typing) and Alt+C open Chat.
- UC-chat-4 (live) Not now on a route card sends nothing to the topic.
- UC-chat-5 (unit) A card for a new topic whose name or words are close to an active topic says
  "Similar: <topic>, send there?" and "Send to <topic>" sends it there instead; nothing new is made.
- UC-chat-6 (unit) Edit puts the message in a box on the card; Send sends the edited text. Send
  elsewhere opens the topic switcher ("Send this message to which topic?") and sends it to the
  pick (with the edited text when editing).
- UC-chat-7 (unit) `nier serve` makes Chat at start and `GET /api/chat` only reads it; while it
  answers 404 the Chat button is disabled ("Chat is not available yet") and no error toast shows.
- UC-chat-8 (e2e) A reply that arrives while Chat is closed puts a blue dot on the Chat button; it
  goes once the reply is read.
- UC-chat-9 (unit) A card for an existing topic goes to its last active open thread, the one
  `message_topic` would pick; a paused thread is skipped.
- UC-chat-10 (unit) Chat sends nothing to a topic without a card: `message_topic` from Chat is
  refused, and so is adding or moving an agent to-do into another topic, handing a to-do of
  another topic to its sessions, or dating, rewording or reopening an agent to-do there; each
  refusal says to use propose-route. Chat still closes such a to-do. Topics keep all of these.
- UC-chat-11 (unit) Chat's topic lines, at its start and in `topic_list`, give the goal, or the
  three most recent thread titles when there is none, and where the topic stands: waiting for you,
  working or quiet. A private topic's line adds neither.
- UC-chat-12 (unit, live) Chat cannot do a topic's work itself: its worker is refused file writes
  outside its own folders, changes to a repository, builds, installs, deploys, the capture tool and
  the tools that start agents, and its start text does not say how to work on a repository. A topic's
  worker starts as before. This holds for a
  Claude Code worker only, and a script or inline code that writes elsewhere is not caught.
- UC-chat-13 (unit) Nier lists what Chat sent by route cards, newest first: working, waiting for you,
  finished with the first line of the answer, no answer yet or not delivered. Chat reads the list with
  `list_sent` and gets the unfinished lines when it starts; a private topic's line says only what was
  sent. A topic's worker has no such tool.
- UC-chat-14 (e2e, unit) Above two or more open cards of the same reply, Send all sends each card as
  it stands (an edited one with its edited text), oldest first; a card that cannot be sent stays open
  and says why. On a phone the button is under the last card, elsewhere above the first.
- UC-chat-15 (unit) Chat reads in full a message of any topic that is not private, by the id
  `search_all` printed, or without an id the last 5 answers of one; a topic's worker still reads only
  its own.
- UC-chat-16 (unit) On an engine that cannot hold Chat back, its conversation says so, and after a
  turn that did a topic's work (by the same rules, the calls that failed left out) it names what was
  done. A script or a redirect that writes elsewhere is not seen.
- UC-chat-17 (e2e, unit) Above Chat, one closed line says how many of the requests it sent wait for the
  person, work, are finished or answered; a click or the keyboard opens one row per request with a
  button to its topic, and each window remembers that. Nothing shows when nothing was sent. "Finished"
  is said only when Nier saw the turn end; otherwise the request is "answered".
- UC-chat-18 (e2e, unit) Once the person had the topic in front of them, by any way and on any device,
  its row leaves the line and the totals. It comes back when the request finishes, is answered or waits
  for the person after that visit. Chat's own list keeps everything.
- UC-chat-19 (e2e, unit) A fact or decision goes on a note card. "Note it in <topic>" wakes nobody: the
  topic's agent reads the note after the next message the topic gets, and the topic shows one folded
  line. A command takes no note.
- Failure: Not now sends nothing; propose-route from a non-Chat worker is 400; Chat never takes a
  slot and is hidden from the switcher.
