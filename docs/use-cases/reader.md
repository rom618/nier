# Reader

As a user, I want to read the docs, rules and skill packages my agents work with inside Nier, so that I never
open another tool to see what they were told. Repositories: `NIER_READER_REPOS` ([configuration](../configuration.md)).

- UC-reader-1 (e2e) The logo opens the packages by category with their tags; a package opens its overview; Back returns.
- UC-reader-2 (e2e) Relative links open in place; links that leave the repository do not.
- UC-reader-3 (e2e) A docs repository lists its topics with their status, and the search reads the full text.
- UC-reader-4 (e2e) The docs button of a topic opens its page; Files stays a tab.
- UC-reader-5 (e2e) "Ask to change this" drafts a request in Chat that names the file; nothing is sent.
- UC-reader-6 (e2e) Refresh reads the packages again and pulls a docs repository.
- UC-reader-7 (e2e) A skill page shows its name and description on top; the search finds a package by its description.
- UC-reader-8 (e2e) Sections start folded, unfold on a click, stay open after a reload, and open by themselves around
  the page shown.
