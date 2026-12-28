import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Topic } from "../api/types";

const fake = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null, body: { classList: { toggle: () => undefined } }, hasFocus: () => false, addEventListener: () => undefined });
  return { live: null as null | ((live: boolean) => void), engines: vi.fn(), topics: vi.fn() };
});
vi.mock("../api/stream", async (orig) => ({ ...(await orig<object>()), openStream: (_: unknown, live: (live: boolean) => void) => ((fake.live = live), { close: () => undefined }) }));
vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  getMe: async () => ({ read_only: false, mirror: false, as_of: null, host_label: null }),
  getEngines: fake.engines,
  listTopics: fake.topics,
  listItems: async () => [],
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

const topic = { id: 7, name: "tulip", state: "active", kind: "task", threads: [{ id: 7, topic_id: 7, engine: "claude-code", state: "idle" }] } as unknown as Topic;
const engine = { name: "claude-code", label: "Claude Code", capabilities: [], models: [], models_error: null };
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  store.set({ topics: [], current: null, events: {}, toast: null, engines: {}, view: "chat", loaded: false });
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
