import { describe, expect, it } from "vitest";
import type { ToldRule } from "../api/types";
import { cellText, choicesOf, nextSort, repoLine, shownRules, sizeText, startPicks, stateText, toggleChoice, togglePick } from "./rules";

const rule = (id: string, over: Partial<ToldRule>): ToldRule =>
  ({ id, kind: "habit", title: id, order: 4, from: "Nier, habit", always: false, on: true, text: "", bytes: 100, tick: false, depends: [], unavailable: null, new_text: null, replaced_by: null, changed_at: null, company: false, given: false, engines: [], ...over }) as ToldRule;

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
    expect(stateText(rule("questions", { on: false, replaced_by: "garden-rules" }))).toBe("garden-rules wins");
  });
});

describe("the repository's part", () => {
  const now = new Date(2026, 11, 29, 15, 0);
  const at = new Date(2026, 11, 29, 9, 12).getTime();
  const repo = { name: "garden-rules", title: "Garden rules", address: "/g", read_at: at, set_by_config: false, company: false, error: null };

  it("says when it was read and how many rules changed today", () => {
    expect(repoLine(repo, [rule("a", { changed_at: at }), rule("b", { changed_at: at - 3 * 86400000 })], now)).toBe("Your repository, read today 09:12, 1 rule changed");
    expect(repoLine({ ...repo, read_at: at - 86400000, set_by_config: true }, [], now)).toBe("Your repository, read 28 Dec 09:12, set by configuration");
    expect(repoLine({ ...repo, read_at: null, set_by_config: true }, [], now)).toBe("The company's repository, not read yet, set by configuration");
    expect(repoLine({ ...repo, read_at: null }, [], now)).toBe("Your repository, not read yet");
  });

  it("names the engines when only some are concerned", () => {
    expect(stateText(rule("questions", { replaced_by: "garden-rules", engines: ["Codex", "pi"] }))).toBe("garden-rules wins on Codex, pi");
    expect(stateText(rule("repo-a", { kind: "repo", engines: ["Codex"] }))).toBe("Codex only");
  });

  it("says a rule comes from the company", () => {
    expect(stateText(rule("repo-a", { company: true, always: true }))).toBe("from your company");
    expect(repoLine({ ...repo, company: true, set_by_config: true }, [], now)).toBe("From your company, read today 09:12, set by configuration");
  });

  it("gives a file read by the engine itself no box, no size and the last place", () => {
    const outside = rule("outside-0", { kind: "outside", order: 0, from: "Outside Nier", bytes: 0 });
    expect([cellText(outside, "on"), cellText(outside, "order"), cellText(outside, "size"), stateText(outside)]).toEqual(["", "-", "", ""]);
    expect(ids(shownRules([outside, ...rules], {}, { column: "order", desc: false })).pop()).toBe("outside-0");
  });
});
