import type { UpdatePrompt, UpdateRun } from "../src/api/types";

export const fakeRun = (over: Partial<UpdateRun> = {}): UpdateRun => ({
  id: 1, started: Date.now() - 12 * 60000, ended: null, result: null, reason: null, total: 14, standing: 0, undone: null, changes: [], kept: [], left: [], ...over,
});

export const fakeCard = (): UpdatePrompt => ({
  id: "later-sort", title: "Sort the old Later tasks", why: "Replies no longer create tasks by themselves. The old ones stayed.", state: "offered", thread_id: 0, item_id: null, found: 14, subject: "item", may_change: ["tasks"],
  condition: "closes a task only with proof or your answer", never_touches: "lines imported from your to-do files, private topics", model: "opus", effort: "high",
  prompt: "Many open tasks were made automatically from replies. Most are finished, outdated, or work an agent can do. Go through each one, so that only what you must do and still want is left.\n",
  words: null, waits: null, run: null,
});

export const FAKE_ROWS = ["Renew the garden club card", "Choose the paint for the shed", "Return the library books", "Clean the water tank"];

export const FAKE_CHANGES = ["Closed: Buy the new hose", "Closed: Book the van", "Given to the agent: Check the backup"];

export function fakeAnswer(u: UpdatePrompt, choice: string, words: string | null) {
  if (words !== null) u.words = words || null;
  if (choice === "stop") {
    u.state = "failed";
    u.run = { ...(u.run ?? fakeRun()), result: "stopped", reason: "stopped by you" };
  } else if (choice === "accept") {
    u.state = "running";
    u.run = fakeRun({ left: FAKE_ROWS.map((label, id) => ({ subject: "item", id, label, topic_id: 1 })) });
  } else {
    u.state = choice === "later" ? "later" : "skipped";
  }
}

export function fakeUndo(u: UpdatePrompt, dryRun: boolean) {
  const refused = [{ what: "Clean the water tank", by: "you" as const, why: "item 12 changed since" }];
  const out = { dry_run: dryRun, undone: Array.from({ length: 10 }, (_, i) => `closed item ${i + 1}`), changes: [{ action: "item_close", count: 6 }, { action: "item_owner", count: 4 }], refused };
  if (!dryRun && u.run) u.run = { ...u.run, standing: 1 };
  return out;
}
