import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const fake = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null, body: { classList: { toggle: () => undefined } }, hasFocus: () => false, addEventListener: () => undefined });
  return { live: null as null | ((live: boolean) => void), engines: vi.fn(), topics: vi.fn(), items: vi.fn() };
});
vi.mock("../api/stream", async (orig) => ({ ...(await orig<object>()), openStream: (_: unknown, live: (live: boolean) => void) => ((fake.live = live), { close: () => undefined }) }));
vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  getMe: async () => ({ read_only: false, mirror: false, as_of: null, host_label: null }),
  getEngines: fake.engines,
  listTopics: fake.topics,
  listItems: fake.items,
  getWorkers: async () => ({}),
  getSlots: async () => ({ slots: [], pinned: [] }),
  getStats: async () => null,
  getUsage: async () => ({ model: "none" }),
  getThreadAccounts: async () => [],
  listEvents: async () => [],
  markRead: async () => undefined,
}));

const store = await import("./store");
const { init, stopStream } = await import("./slices/stream");
const { ApiError } = await import("../api/client");
const actions = await import("./actions");
const { blockersOf } = await import("./selectors");

const topic = { id: 7, name: "tulip", state: "active", kind: "task", threads: [{ id: 7, topic_id: 7, engine: "claude-code", state: "idle" }] } as unknown as Topic;
const engine = { name: "claude-code", label: "Claude Code", capabilities: [], models: [], models_error: null };
const flush = () => new Promise((r) => setTimeout(r, 0));
const permission = { id: 1, created: 1, kind: "permission", text: "Allow?", short: "allow", topic_id: 7, thread_id: 7, blocking: true, state: "open", choices: [{ id: "allow", label: "Allow" }], allow_other: false } as unknown as Item;
const shown = () => blockersOf(store.getState(), 7).map((i) => i.id);

beforeEach(() => {
  store.set({ topics: [], current: null, items: [], events: {}, typedAt: {}, formHold: {}, forms: {}, toast: null, engines: {}, view: "chat", loaded: false, loadError: null });
  fake.items.mockReset().mockResolvedValue([]);
  fake.engines.mockReset().mockResolvedValue([engine]);
  fake.topics.mockReset().mockResolvedValue([topic]);
});

describe("starting the app", () => {
  it("keeps the view the person opened while it was loading", async () => {
    let answer: (t: Topic[]) => void = () => undefined;
    fake.topics.mockReturnValue(new Promise<Topic[]>((ok) => (answer = ok)));
    const started = init();
    await flush();
    store.set({ view: "reader" });
    answer([topic]);
    await started;
    expect(store.getState().current).toBe(7);
    expect(store.getState().view).toBe("reader");
    stopStream();
  });

  it("leaves a lost connection to its own line, and loads the engines once it is back", async () => {
    fake.engines.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    await init();
    await flush();
    expect(store.getState().toast).toBeNull();
    fake.live!(false);
    fake.live!(true);
    await flush();
    expect(Object.keys(store.getState().engines)).toEqual(["claude-code"]);
    stopStream();
  });

  it("says that the engine features are unknown when the server answers with an error", async () => {
    fake.engines.mockRejectedValue(new ApiError(500, "boom"));
    await init();
    await flush();
    expect(store.getState().toast?.text).toBe("Engine features unknown: boom");
    stopStream();
  });
});

describe("a form and the person typing", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    stopStream();
    vi.useRealTimers();
  });

  it("UC-takeover-4: holds a form that a reconnect brings while the person types", async () => {
    await init();
    actions.noteTyping(7, "wait");
    fake.items.mockResolvedValue([permission]);
    fake.live!(false);
    fake.live!(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(store.getState().items).toHaveLength(1);
    expect(shown()).toEqual([]);
  });

  it("UC-takeover-4: releases a held form while no writing box is on the screen", async () => {
    await init();
    actions.noteTyping(7, "wait");
    actions.applyItem(permission);
    expect(store.getState().formHold).toEqual({ 1: 7 });
    await vi.advanceTimersByTimeAsync(10500);
    expect(store.getState().formHold).toEqual({});
  });
});

describe("a window opened before the server answers", () => {
  it("runs the first load again once the stream is up", async () => {
    fake.topics.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    await init();
    expect(store.getState().loadError).toBe("Failed to fetch");
    fake.live!(true);
    await flush();
    await flush();
    expect(store.getState().loadError).toBeNull();
    expect(store.getState().current).toBe(7);
    stopStream();
  });
});
