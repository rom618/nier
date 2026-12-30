import { describe, expect, it } from "vitest";
import type { Dispatch, Topic } from "../api/types";
import { sentWhen, totals, unseen, visitedSince } from "./sent";

const sent = (topic: string, state: Dispatch["state"], sent_at: number, seen = false) => ({ topic, state, sent_at, seen }) as Dispatch;

describe("what Chat sent", () => {
  const list = [sent("a", "working", 1), sent("b", "answered", 2), sent("c", "waiting", 3), sent("d", "working", 4), sent("e", "finished", 5, true)];
  it("leaves out what was seen and puts what waits first, then newest first", () => {
    expect(unseen(list).map((d) => d.topic)).toEqual(["c", "d", "a", "b"]);
  });
  it("counts each state that has something", () => {
    expect(totals(unseen(list))).toEqual([
      { state: "waiting", count: 1 },
      { state: "working", count: 2 },
      { state: "answered", count: 1 },
    ]);
    expect(totals([])).toEqual([]);
  });
  it("says today's time, yesterday or the day", () => {
    const now = new Date(2026, 11, 29, 15, 0).getTime();
    expect(sentWhen(new Date(2026, 11, 29, 10, 42).getTime(), now)).toContain("42");
    expect(sentWhen(new Date(2026, 11, 28, 23, 0).getTime(), now)).toBe("yesterday");
    expect(sentWhen(new Date(2026, 11, 20, 9, 0).getTime(), now)).toContain("20");
  });
});

describe("a topic visited since", () => {
  const topic = { threads: [{ id: 1, read_at: 100 }, { id: 2, read_at: null }] } as unknown as Topic;
  it("is one of its conversations read after that time, the asking one aside", () => {
    expect(visitedSince(topic, null, 90)).toBe(true);
    expect(visitedSince(topic, null, 110)).toBe(false);
    expect(visitedSince(topic, 1, 90)).toBe(false);
    expect(visitedSince(undefined, null, 0)).toBe(false);
  });
});
