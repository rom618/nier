# Listeners

As a user, I want Nier to wait for something for me, then prompt the agent or run a command, so that no agent runs and no
token is spent until there is a signal.

A listener belongs to a conversation: one source (webhook, command or file), one effect (a prompt or a command), a state.
It follows its conversation when topics are moved, split or merged. The header button "listeners" opens the topic's list;
on the phone it is in the "…" menu, read-only.

## Sources

- UC-listeners-1 (cargo) **Command**: Nier runs it every 1, 5, 15 or 60 minutes, as you. A signal is output that is new.
  Exit 0 with no output, or another exit code with nothing on stderr, is nothing new. An error on stderr, a command that
  cannot start or one over 60 s is a failed check; after 3 in a row the listener is failing and checks less often, at most
  every hour. The first check only records what is there.
- UC-listeners-2 (cargo) **File**: one look a minute. A signal when its size or date changed and stayed the same for two
  looks. Its contents are never read. A folder, a relative path or a private path is refused.
- UC-listeners-3 (cargo) **Webhook**: any site or script calls an address of Nier. An optional condition keeps only calls
  where a field of a JSON or form body has one of the given values. The same delivery id twice is one signal. Where the
  address is the only proof, a GET that is not a site's check is a signal too: no body, the condition reads the query.

## Effects

- UC-listeners-4 (cargo) **Prompt**: all the waiting signals go in one message, to the listener's conversation once it is
  free, or to another open one of the topic if it is done or archived. A paused conversation keeps them.
- UC-listeners-5 (cargo) The agent reads what was received only where you ticked it, between two random markers that say it
  is outside data. Unticked, it gets the name, number, time and the field of the condition. An agent cannot tick it for a
  webhook. Marking lowers the risk of an agent following outside text, it does not remove it.
- UC-listeners-6 (cargo) **Command**: one run per signal, one at a time, in the topic's folder, as you. The signals are in
  the JSON file named by `NIER_SIGNAL_FILE`, never in the command line. No token is spent and the agent is not told.

## States

- UC-listeners-7 (cargo) **On hold**, Nier goes on listening and keeps each signal; **off**, it does not listen. Resume sends
  one message with all that waits, or runs the command once with all of them. What you held or turned off, only you resume.
  If Nier restarts after Resume and before that run, the command runs once per signal instead.
- UC-listeners-8 (cargo) Hold and waiting signals survive a new session and a restart of Nier. What was being sent or run at
  a stop is marked unknown and never sent or run again. A command still running at a stop is stopped when Nier starts
  again; on Windows it ends with Nier.
- UC-listeners-9 (cargo) There is no limit on signals, prompts or runs. The row shows today's counts. A listener set off by
  its own effect goes on until you or the agent hold it. The last 1,000 signals of a listener are kept, 30 days once used.

## Webhooks

- UC-listeners-10 (cargo) The site proves itself one of three ways: it takes a secret from Nier (signature, or the secret in
  any header), it gives a secret you paste (signature only), or it only takes an address holding a long secret. A wrong or
  missing proof is 401, an unknown address 404. Common signature headers are recognised (GitHub, GitLab, Standard Webhooks,
  Stripe, Slack and others); another one is set by hand. A signed time must be within 5 minutes.
  You see the header names of a refused call, the agent never does. A body over 16 KB is read only once the call is
  proved. A call that does not show the secret takes one of 4 places per listener and has 8 s to send its body. Choosing
  another way of proof, or another source, asks before it deletes a pasted secret.
- UC-listeners-11 (cargo) The address checks sites make before they send events are answered and are not signals.
- UC-listeners-12 (cargo) Webhooks arrive on this computer only. For a site on the internet, you type the outside address of
  your tunnel or proxy; Nier then opens a second port that serves webhooks and nothing else
  ([configuration](../configuration.md#addresses-and-folders)). Nier opens no tunnel. A call made while Nier is stopped or
  the computer sleeps is lost unless the site sends it again. A port that cannot be opened is said in the window, and its
  webhooks are shown as failing, on the header button too. The last call shown is the latest; calls without proof are written once a second at
  most.

## Agents

- UC-listeners-13 (cargo) An agent lists the listeners of its conversation, reads the waiting signals (they are then not
  sent), holds them, resumes what it held and stops those it proposed. Chat and nier-update have none.
- UC-listeners-14 (cargo, e2e) To add or change one, the agent asks one question that shows the whole rule, before and after
  for a change. Nothing starts before Accept. Accepting a change to your listener does not make it the agent's.
