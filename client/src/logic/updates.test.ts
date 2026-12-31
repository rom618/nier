import { describe, expect, it } from "vitest";
import type { Item, UpdatePrompt, UpdateRun } from "../api/types";
import { doneLine, folded, isUpdateCard, mark, mayChange, partlyUndone, settledLine, stateLabel, stays, undoLine, waitLine } from "./updates";

const card: UpdatePrompt = {
  id: "sort", title: "Sort the old Later tasks", why: "w", state: "offered", thread_id: 1, item_id: 2, found: 14, subject: "item", may_change: ["tasks"],
  condition: "", never_touches: "private topics", model: "opus", effort: "high", prompt: "p", words: null, waits: null, run: null,
};

const run: UpdateRun = {
  id: 1, started: 0, ended: null, result: null, reason: null, total: 14, left: [], kept: [], changes: [{ action: "item_close", count: 7 }, { action: "item_owner", count: 4 }], standing: 11, undone: null,
};

describe("update cards", () => {
  it("says the state and marks it", () => {
    expect([stateLabel(card, 0), mark(card), mayChange(card)]).toEqual(["offered", "dot", "tasks, and only these 14"]);
    expect(mayChange({ ...card, condition: "with proof only" })).toBe("tasks, and only these 14; with proof only");
    const running = { ...card, state: "running", run };
    expect([stateLabel(running, 12 * 60000 + 5), mark(running)]).toEqual(["working \u00b7 12 min", "spin"]);
    expect([stateLabel({ ...running, waits: "you" }, 0), mark({ ...running, waits: "you" })]).toEqual(["waiting for you", "dot"]);
    expect([stateLabel({ ...card, state: "failed" }, 0), mark({ ...card, state: "failed" })]).toEqual(["not finished", "bad"]);
    expect([folded({ ...card, state: "undone" }), mark({ ...card, state: "skipped" }), mark({ ...card, state: "later" })]).toEqual([true, "halt", "hollow"]);
  });

  it("counts what Nier reports", () => {
    const left = [1, 2, 3, 4, 5].map((id) => ({ subject: "item" as const, id, label: "l", topic_id: 1 }));
    expect(settledLine({ ...card, state: "running", run: { ...run, left } })).toBe("9 of 14 tasks settled.");
    const kept = [1, 2, 3].map((id) => ({ subject: "item" as const, id, label: "l", reason: "r" }));
    expect(doneLine({ ...card, state: "done", run: { ...run, kept } })).toBe("Checked by Nier: nothing is left to do. 7 tasks closed, 4 given to an agent, 3 left as they are:");
    expect(doneLine({ ...card, state: "done" })).toBe("Checked by Nier: nothing was left to do.");
    expect(undoLine({ dry_run: true, undone: Array(10).fill("x"), refused: [], changes: [{ action: "item_close", count: 6 }, { action: "item_owner", count: 4 }] })).toBe("10 changes go back: 6 tasks open again, 4 tasks return to you.");
  });

  it("shows a partial undo as undone", () => {
    const u = { ...card, state: "done", run: { ...run, standing: 1 } };
    expect([partlyUndone(u), stateLabel(u, 0), mark(u)]).toEqual([true, "undone", "halt"]);
    expect(partlyUndone({ ...u, run })).toBe(false);
  });

  it("names what an accepted prompt waits for", () => {
    const other = { ...card, id: "goals", state: "accepted", waits: "other" as const };
    expect(waitLine(other, [{ ...card, state: "running" }, other])).toBe("Starts when \u201cSort the old Later tasks\u201d is over.");
    expect(waitLine({ ...other, waits: "usage" }, [])).toBe("Starts when there is usage left.");
  });
});

describe("the row of a card", () => {
  const item = { id: 1, kind: "decision", body: '{"id":"sort","verb":"update-prompt"}' } as Item;

  it("is told from other decisions by its body", () => {
    expect([isUpdateCard(item), isUpdateCard({ ...item, body: null }), isUpdateCard({ ...item, kind: "proposal" })]).toEqual([true, false, false]);
  });
});

describe("what an undo leaves", () => {
  const refusal = (by: "you" | "agent" | "unknown" | null) => ({ what: "Clean the water tank", by, why: "a worker of a moved thread is busy" });

  it("says who changed it, else why in Nier's words", () => {
    expect([stays(refusal("you")), stays(refusal("agent")), stays(refusal("unknown")), stays(refusal(null))]).toEqual(["you changed it since", "an agent changed it since", "it was changed since", "a worker of a moved thread is busy"]);
  });
});
