import { describe, expect, it } from "vitest";
import type { ToldRule } from "../api/types";
import { choicesOf, nextSort, shownRules, sizeText, startPicks, stateText, toggleChoice, togglePick } from "./rules";

const rule = (id: string, over: Partial<ToldRule>): ToldRule =>
  ({ id, kind: "habit", title: id, order: 4, from: "Nier, habit", always: false, on: true, text: "", bytes: 100, tick: false, depends: [], unavailable: null, new_text: null, ...over }) as ToldRule;

const rules = [
  rule("folders", { kind: "needed", order: 2, from: "Nier, needed", always: true, bytes: 1800 }),
  rule("list", { kind: "needed", order: 2, from: "Nier, needed", always: true, bytes: 1600 }),
  rule("questions", { on: false, bytes: 800 }),
  rule("notes", { kind: "topic", order: 1, from: "Topic recipe-box", always: true }),
];
const ids = (list: ToldRule[]) => list.map((r) => r.id);

describe("rules table", () => {
  it("sorts by order, keeping the server's order inside one number, and reverses", () => {
    expect(ids(shownRules(rules, {}, { column: "order", desc: false }))).toEqual(["notes", "folders", "list", "questions"]);
    expect(ids(shownRules(rules, {}, { column: "order", desc: true }))).toEqual(["questions", "folders", "list", "notes"]);
  });

  it("sorts sizes by number, not by their text", () => {
    expect(ids(shownRules(rules, {}, { column: "size", desc: false }))).toEqual(["notes", "questions", "list", "folders"]);
    expect([sizeText(1945), sizeText(60), sizeText(42)]).toEqual(["1.9 KB", "0.1 KB", "<0.1 KB"]);
  });

  it("keeps the rows that match several choices in every filtered column", () => {
    const filters = { from: ["Nier, needed", "Nier, habit"], on: ["off", "always"] };
    expect(ids(shownRules(rules, filters, { column: "title", desc: false }))).toEqual(["folders", "list", "questions"]);
  });

  it("drops a filter once every choice is ticked again", () => {
    const choices = choicesOf(rules, "on");
    expect(choices).toEqual(["always", "off"]);
    const one = toggleChoice({}, "on", "off", choices);
    expect(one).toEqual({ on: ["always"] });
    expect(toggleChoice(one, "on", "off", choices)).toEqual({});
  });

  it("turns the sort around only on the sorted column", () => {
    expect(nextSort({ column: "order", desc: false }, "order")).toEqual({ column: "order", desc: true });
    expect(nextSort({ column: "order", desc: true }, "from")).toEqual({ column: "from", desc: false });
  });
});

describe("coding rules", () => {
  const coding = [
    rule("plan-first", { kind: "coding", on: false, tick: true }),
    rule("ui-proof", { kind: "coding", on: false, tick: true, unavailable: { tag: "no pictures here", why: "off" } }),
    rule("follow-plan", { kind: "coding", on: false, depends: ["plan-first"] }),
  ];

  it("opens with the proposed rules this computer can follow, then with the ones in use", () => {
    expect(startPicks(coding)).toEqual(["plan-first"]);
    expect(startPicks([coding[0], rule("follow-plan", { kind: "coding", on: true })])).toEqual(["follow-plan"]);
  });

  it("takes a rule with what it depends on, and drops it with what depends on it", () => {
    expect(togglePick(coding, [], "follow-plan")).toEqual(["plan-first", "follow-plan"]);
    expect(togglePick(coding, ["plan-first", "follow-plan"], "plan-first")).toEqual([]);
    expect(togglePick(coding, ["plan-first", "follow-plan"], "follow-plan")).toEqual(["plan-first"]);
  });

  it("says why a rule is not sent", () => {
    expect(stateText(coding[1])).toBe("no pictures here");
    expect(stateText(coding[0])).toBe("off");
    expect(stateText(rule("a", { new_text: "x" }))).toBe("new wording");
  });
});
