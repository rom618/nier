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
- Failure: Not now sends nothing; propose-route from a non-Chat worker is 400; Chat never takes a
  slot and is hidden from the switcher.
