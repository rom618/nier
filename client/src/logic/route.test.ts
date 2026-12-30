import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { replyGroups, routeAnswer, useInsteadNote } from "./route";

describe("route card answers", () => {
  it("send carries the other topic and the edited text only when given", () => {
    expect(routeAnswer()).toEqual({ choice: "send" });
    expect(routeAnswer(7)).toEqual({ choice: "send", topic_id: 7 });
    expect(routeAnswer(undefined, "edited")).toEqual({ choice: "send", text: "edited" });
    expect(routeAnswer(7, "edited")).toEqual({ choice: "send", topic_id: 7, text: "edited" });
  });
  it("refusing a proposed topic for a similar one tells the agent which", () => {
    expect(useInsteadNote("rabbit")).toBe("A similar topic exists: rabbit. Use it instead of making a new topic.");
  });
});

describe("cards of one reply", () => {
  const card = (id: number, created: number) => ({ id, created }) as Item;
  const said = (ts: number) => ({ kind: "user_text" as const, ts });
  it("holds together the cards made after the same message", () => {
    const events = [said(10), { kind: "assistant_text" as const, ts: 25 }, said(30)];
    expect(replyGroups([card(1, 20), card(2, 26), card(3, 40)], events).map((g) => g.map((c) => c.id))).toEqual([[1, 2], [3]]);
  });
  it("has no group without cards", () => {
    expect(replyGroups([], [said(1)])).toEqual([]);
  });
});
