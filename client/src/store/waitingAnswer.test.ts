import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const { answerItem } = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  return { answerItem: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), answerItem }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const { waitTargets } = await import("../logic/threads");
const { waitingToSend } = await import("../logic/outbox");

const item: Item = { id: 1, kind: "question", text: "Deploy?", short: "Deploy?", topic_id: 30, thread_id: 30, blocking: true, created: 1, state: "open", choices: [{ id: "yes", label: "Yes" }] };
const stored: Item = { ...item, state: "selected", selected: { choice: "yes", note: null } };
const topic = { id: 30, name: "tulip", threads: [{ id: 30, topic_id: 30, engine: "claude-code", state: "active" }] } as unknown as Topic;

beforeEach(() => {
  store.set({ topics: [topic], current: 30, items: [stored], events: { 30: [] }, sending: {}, formHold: {}, picks: {} });
});

describe("an answer stored that the agent does not have yet", () => {
  it("is not asked again, and waits on nobody", () => {
    expect(selectors.blockersOf(store.getState(), 30)).toEqual([]);
    expect(waitTargets(topic, store.getState().items, {})).toEqual([]);
    expect(waitingToSend(stored)).toBe(true);
    expect(waitingToSend(item)).toBe(false);
  });

  it("is not written in the conversation as sent", async () => {
    store.set({ items: [item] });
    answerItem.mockResolvedValue(stored);
    expect(await actions.commitAnswer(item, { ans: "yes", label: "Yes", note: "" })).toBe(true);
    expect(store.getState().events[30]).toEqual([]);
    expect(store.getState().items).toEqual([stored]);
  });
});
