# Update prompts

As a user, I want to decide on a card what an update may do on my data, so that nothing is changed without my yes and everything it changed can be put back.

- UC-update-1 (e2e `update-prompts.spec.ts`, tests `update_card.rs`) A new version that finds work for one of its prompts shows a card in the conversation of that version in nier-update, and a row in the rail that opens it. The card says what it works on, what it may change, what it never touches, the model, and the full prompt. Nothing runs before Accept.
- UC-update-2 (e2e, `update_card.rs`) Accept starts, with the words typed on the card; Later keeps the card without asking again; Skip folds it to one line where Accept stays. The same answers work from the rail, and from a paired phone.
- UC-update-3 (e2e, `update_run.rs`) One run at a time. Nier counts itself what is settled; it asks the agent once to finish, then says what is not settled and offers Run again, Undo and Leave it. A question to the user is not a try. Stop ends the run at once.
- UC-update-4 (`update_limits.rs`) During a run the server lets the agent change only the kinds on the card, and only the rows counted when the run started. Private topics are left out. Nier refuses any other change through its own tools.
- UC-update-5 (e2e, `update_undo.rs`) One Undo per prompt puts back every change of its runs, after showing what goes back. What was changed since is left as it is and named.
- UC-update-6 (tests `update_prompts_eval.rs`, `workflows.rs`) The first two prompts sort the old Later tasks and write the missing goals. The release notes name each prompt a version adds: "This update may ask you: <title>".
