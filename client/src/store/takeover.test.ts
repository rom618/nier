import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const { sendMessage, answerItem, markRead, listEvents } = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  return { sendMessage: vi.fn(), answerItem: vi.fn(), markRead: vi.fn(), listEvents: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage, answerItem, markRead, listEvents }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const apiClient = await import("../api/client");

const item = (id: number, over: Partial<Item> = {}): Item => ({
  id,
  kind: "question",
  text: `Question ${id}`,
  short: `Question ${id}`,
  topic_id: 30,
  thread_id: 30,
  blocking: true,
  created: id,
  state: "open",
  choices: [{ id: "yes", label: "Yes" }],
  allow_other: true,
  ...over,
});

const topic = { id: 30, name: "tulip", threads: [{ id: 30, topic_id: 30, engine: "claude-code" }] } as unknown as Topic;
const blockers = () => selectors.blockersOf(store.getState(), 30).map((i) => i.id);
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  sendMessage.mockReset();
  store.set({ topics: [topic], current: 30, items: [item(1), item(2, { kind: "permission" }), item(3, { thread_id: 31 }), item(4, { kind: "script" })], events: {}, forms: {}, sending: {}, toast: null });
});

describe("UC-takeover-3: sending closes the forms of the thread at once", () => {
  it("hides this thread's questions and permissions and leaves the rest", () => {
    sendMessage.mockReturnValue(new Promise(() => {}));
    actions.sendComposer("use green", false);
    expect(blockers()).toEqual([4]);
  });

  it("keeps them closed when the server says it overtook them", async () => {
    sendMessage.mockResolvedValue({ event_id: 9, overtaken: [1, 2] });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([4]);
  });

  it("brings them back, with a toast, when the send fails", async () => {
    sendMessage.mockRejectedValue(new apiClient.ApiError(400, "boom"));
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 4]);
    expect(store.getState().toast?.text).toContain("the form is back");
  });

  it("brings them back when the server closed none", async () => {
    sendMessage.mockResolvedValue({ event_id: 9 });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 4]);
  });
});

describe("UC-takeover-4: the store holds a form that arrives while the person types", () => {
  it("hides it for 15 s after the last keystroke, then shows it and keeps it", () => {
    vi.useFakeTimers();
    vi.setSystemTime(100000);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(30, "stop");
    actions.applyItem(item(7));
    expect(blockers()).toEqual([]);
    expect(store.getState().formHold).toEqual({ 7: 30 });
    vi.setSystemTime(100000 + 14999);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(100000 + 15000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([7]);
    actions.noteTyping(30, "stop again");
    expect(blockers()).toEqual([7]);
    vi.useRealTimers();
  });

  it("a keystroke keeps pushing the end, and a form arriving after a quiet pause shows at once", () => {
    vi.useFakeTimers();
    vi.setSystemTime(0);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(30, "a");
    vi.setSystemTime(10000);
    actions.noteTyping(30, "ab");
    actions.applyItem(item(8));
    vi.setSystemTime(20000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(25000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([8]);
    actions.applyItem(item(9));
    expect(blockers()).toEqual([8, 9]);
    vi.useRealTimers();
  });

  it("emptying the box or sending ends the typing", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1000);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(30, "a");
    actions.noteTyping(30, "");
    actions.applyItem(item(10));
    expect(blockers()).toEqual([10]);
    vi.useRealTimers();
  });
});

describe("UC-takeover-7: a form shows only in the thread that asked it", () => {
  const two = { id: 30, name: "tulip", threads: [{ id: 30, topic_id: 30, engine: "claude-code" }, { id: 31, topic_id: 30, engine: "claude-code" }] } as unknown as Topic;
  const here = (thread: number) => selectors.blockersOf(store.getState(), thread).map((i) => i.id);

  beforeEach(() => {
    answerItem.mockReset();
    markRead.mockReset().mockResolvedValue(undefined);
    listEvents.mockReset().mockResolvedValue([]);
    store.set({ topics: [two], current: 30, items: [item(1), item(5, { thread_id: 31 })], events: {}, forms: {}, sending: {}, toast: null });
  });

  it("shows an item of thread 31 only while thread 31 is current", () => {
    store.set({ items: [item(5, { thread_id: 31 })] });
    expect(here(30)).toEqual([]);
    store.set({ current: 31 });
    expect(here(31)).toEqual([5]);
  });

  it("keeps the form state of each thread apart", async () => {
    store.set({ forms: { 30: { idx: 0, answers: { 1: { sel: 0 } } } } });
    await actions.openThread(31);
    expect(store.getState().forms[31]).toEqual({ idx: 0, answers: {} });
    expect(store.getState().forms[30]).toEqual({ idx: 0, answers: { 1: { sel: 0 } } });
  });

  it("sends only the answers of the current thread", async () => {
    answerItem.mockResolvedValue(item(1, { state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } }));
    store.set({ forms: { 30: { idx: 0, answers: { 1: { sel: 0 } } }, 31: { idx: 0, answers: { 5: { sel: 0 } } } } });
    await actions.sendAnswers();
    expect(answerItem.mock.calls.map((c) => c[0])).toEqual([1]);
  });

  it("shows two items of the same thread, oldest first", () => {
    store.set({ items: [item(8, { created: 20 }), item(7, { created: 10 })] });
    expect(here(30)).toEqual([7, 8]);
  });
});

describe("UC-takeover-8: the other threads show where a question waits", () => {
  const three = {
    id: 30,
    name: "tulip",
    threads: [30, 31, 32].map((id) => ({ id, topic_id: 30, engine: "claude-code" })),
  } as unknown as Topic;
  const other = { id: 9, name: "other", threads: [{ id: 90, topic_id: 9, engine: "claude-code" }] } as unknown as Topic;
  const elsewhere = () => selectors.formsElsewhere(store.getState()).map((i) => i.id);

  beforeEach(() => {
    store.set({ topics: [three, other], current: 30, items: [item(5, { thread_id: 31 })], sending: {}, formHold: {} });
  });

  it("lists an item waiting in another thread, and not once that thread is current", () => {
    expect(elsewhere()).toEqual([5]);
    store.set({ current: 31 });
    expect(elsewhere()).toEqual([]);
  });

  it("leaves out sending, closed and held items", () => {
    store.set({
      items: [
        item(5, { thread_id: 31 }),
        item(6, { thread_id: 31 }),
        item(7, { thread_id: 31, closed: { line: "done", fail: false, blocking: true, log: [] } }),
        item(9, { thread_id: 31 }),
      ],
      sending: { 6: true },
      formHold: { 9: 30 },
    });
    expect(elsewhere()).toEqual([5]);
  });

  it("leaves out another topic's item", () => {
    store.set({ items: [item(5, { thread_id: 90, topic_id: 9 })] });
    expect(elsewhere()).toEqual([]);
  });

  it("lists several threads, oldest first", () => {
    store.set({ items: [item(6, { thread_id: 32, created: 20 }), item(5, { thread_id: 31, created: 10 })] });
    expect(elsewhere()).toEqual([5, 6]);
  });
});
