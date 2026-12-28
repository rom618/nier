import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenTarget, Thread, Topic } from "../api/types";

vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  markRead: vi.fn().mockResolvedValue({ read_seq: 1 }),
  listEvents: vi.fn().mockResolvedValue([{ id: 40, thread_id: 2, seq: 1, ts: 0, kind: "assistant_text", role: "assistant", body: { text: "here" } }]),
  getCommands: vi.fn().mockResolvedValue([]),
}));

const store = await import("./store");
const actions = await import("./actions");

const th = (id: number, last: number): Thread =>
  ({ id, topic_id: 69, parent_thread_id: null, title: `t${id}`, base: "active", state: "idle", last_line: "", depth: 0, archived: false, last_activity: last, engine: "claude-code" }) as Thread;
const topic = (threads: Thread[]) => ({ id: 69, name: "accounts", state: "archived", goal: "", threads }) as unknown as Topic;
const target = (more: Partial<OpenTarget>): OpenTarget => ({ topic_id: 69, topic: "accounts", ...more });

beforeEach(() => {
  store.set({ topics: [topic([th(1, 10), th(2, 20)])], items: [], workers: {}, turn: {}, current: null, lastThread: { 69: 1 }, jump: null, toast: null, events: {}, fetched: {} });
});

describe("the button that opens a topic", () => {
  it("opens the thread on the message", async () => {
    await actions.openTarget(target({ thread_id: 2, event_id: 40 }));
    expect(store.getState().current).toBe(2);
    expect(store.getState().jump).toEqual({ thread: 2, event: 40, transcript: null });
  });
  it("opens the thread", async () => {
    await actions.openTarget(target({ thread_id: 2 }));
    expect(store.getState().current).toBe(2);
    expect(store.getState().jump).toBeNull();
  });
  it("opens the topic, an archived one included", async () => {
    await actions.openTarget(target({}));
    await vi.waitFor(() => expect(store.getState().current).toBe(1));
  });
  it("falls back to the topic when the thread is gone", async () => {
    await actions.openTarget(target({ thread_id: 9, event_id: 40 }));
    await vi.waitFor(() => expect(store.getState().current).toBe(1));
    expect(store.getState().jump).toBeNull();
  });
  it("says so when the topic is gone too", async () => {
    await actions.openTarget(target({ topic_id: 70, topic: "old-stuff", thread_id: 9 }));
    expect(store.getState().current).toBeNull();
    expect(store.getState().toast?.text).toBe("old-stuff can no longer be opened");
  });
  it("says so when the topic has no conversation left", async () => {
    store.set({ topics: [topic([])] });
    await actions.openTarget(target({}));
    expect(store.getState().toast?.text).toBe("accounts can no longer be opened");
  });
});
