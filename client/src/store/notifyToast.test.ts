import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const app = vi.hoisted(() => ({ invoke: vi.fn(), send: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), isDesktop: () => true }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: app.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => vi.fn()) }));
vi.mock("@tauri-apps/plugin-notification", () => ({ onAction: vi.fn(async () => ({ unregister: vi.fn() })), sendNotification: app.send }));

const store = await import("./store");
const { installNotifications } = await import("./notify");

const topic = { id: 7, name: "harbour <&> é", state: "active", threads: [] } as unknown as Topic;
const question = { id: 1, topic_id: 7, closed: false, blocking: true, created: 1, short: "go?" } as unknown as Item;
const plugin = { title: "harbour <&> é needs you", body: "go?", extra: { topic: 7 } };
let off = () => {};

async function notified(userAgent: string) {
  vi.stubGlobal("navigator", { userAgent });
  off = installNotifications();
  store.set({ items: [question] });
  await vi.advanceTimersByTimeAsync(5000);
}
const toasts = () => app.invoke.mock.calls.filter(([command]) => command === "notify_topic");

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("document", { hasFocus: () => false, visibilityState: "hidden" });
  app.send.mockReset();
  app.invoke.mockReset();
  store.set({ topics: [topic], items: [], loaded: true, loadError: null, readOnly: false, prefs: { ...store.getState().prefs, notify: true } });
});
afterEach(() => {
  off();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("a due notification", () => {
  it("is built by the window on Windows", async () => {
    app.invoke.mockImplementation(async (command: string) => (command === "notify_topic" ? true : null));
    await notified("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(toasts()).toEqual([["notify_topic", { topic: 7, title: plugin.title, body: "go?" }]]);
    expect(app.send).not.toHaveBeenCalled();
  });
  it("is left to the plugin on Windows when nier: belongs to another program", async () => {
    app.invoke.mockImplementation(async (command: string) => (command === "notify_topic" ? false : null));
    await notified("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(app.send.mock.calls).toEqual([[plugin]]);
  });
  it("is left to the plugin elsewhere", async () => {
    app.invoke.mockResolvedValue(null);
    await notified("Mozilla/5.0 (X11; Linux x86_64)");
    expect(toasts()).toEqual([]);
    expect(app.send.mock.calls).toEqual([[plugin]]);
  });
});
