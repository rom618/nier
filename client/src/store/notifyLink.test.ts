import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Topic } from "../api/types";

const app = vi.hoisted(() => ({
  opened: vi.fn(),
  invoke: vi.fn(),
  focus: vi.fn(),
  unlisten: vi.fn(),
  heard: new Map<string, () => void>(),
  kept: null as number | null,
  listening: Promise.resolve(),
}));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), isDesktop: () => true }));
vi.mock("./actions", () => ({ openTopic: app.opened }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: app.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, heard: () => void) => {
    await app.listening;
    app.heard.set(name, heard);
    return app.unlisten;
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ unminimize: vi.fn(), show: vi.fn(), setFocus: app.focus }),
}));
vi.mock("@tauri-apps/plugin-notification", () => ({ onAction: vi.fn(async () => ({ unregister: vi.fn() })), sendNotification: vi.fn() }));

const store = await import("./store");
const { installNotifications } = await import("./notify");

const topic = (id: number, state: Topic["state"]) => ({ id, name: `t${id}`, state, threads: [] }) as unknown as Topic;
const topics = [topic(1, "active"), topic(2, "paused"), topic(3, "done"), topic(4, "archived")];
const settle = () => new Promise((r) => setTimeout(r, 20));
// What the desktop app does with a clicked link: it keeps the number, then says so to whoever listens.
const click = async (id: number) => {
  app.kept = id;
  app.heard.get("open-topic")?.();
  await settle();
};
const takeKept = async (command: string) => {
  if (command !== "pending_topic") return null;
  const kept = app.kept;
  app.kept = null;
  return kept;
};
let off = () => {};

beforeEach(() => {
  vi.stubGlobal("document", { hasFocus: () => true, visibilityState: "visible" });
  app.heard.clear();
  app.opened.mockReset();
  app.focus.mockReset();
  app.unlisten.mockReset();
  app.invoke.mockReset().mockImplementation(takeKept);
  app.kept = null;
  app.listening = Promise.resolve();
  store.set({ topics, items: [], loaded: true, loadError: null });
});
afterEach(() => {
  off();
  vi.unstubAllGlobals();
});

describe("a notification clicked while the window is open", () => {
  it("shows the topic, takes the keyboard and leaves nothing kept", async () => {
    off = installNotifications();
    await settle();
    await click(1);
    await click(2);
    expect(app.opened.mock.calls).toEqual([[1], [2]]);
    expect(app.focus).toHaveBeenCalledTimes(2);
    expect(app.kept).toBeNull();
  });
  it("does nothing for an unknown, done or archived topic", async () => {
    off = installNotifications();
    await settle();
    await click(3);
    await click(4);
    await click(99);
    expect(app.opened).not.toHaveBeenCalled();
    expect(app.focus).not.toHaveBeenCalled();
  });
  it("is no longer heard once the window lets go", async () => {
    off = installNotifications();
    await settle();
    off();
    expect(app.unlisten).toHaveBeenCalledTimes(1);
  });
});

describe("a notification clicked while the window loads", () => {
  it("shows the topic once the store has loaded, once", async () => {
    store.set({ topics: [], loaded: false });
    off = installNotifications();
    await settle();
    await click(1);
    await click(2);
    expect(app.opened).not.toHaveBeenCalled();
    store.set({ topics });
    store.set({ loaded: true });
    await settle();
    store.set({ items: [] });
    await settle();
    expect(app.opened.mock.calls).toEqual([[2]]);
  });
  it("is not lost when it comes before the window listens", async () => {
    let listen = () => {};
    app.listening = new Promise<void>((r) => (listen = r));
    off = installNotifications();
    await settle();
    await click(1);
    listen();
    await settle();
    expect(app.opened.mock.calls).toEqual([[1]]);
  });
});

describe("a notification clicked while Nier was closed", () => {
  it("is read after the store has loaded", async () => {
    app.kept = 1;
    store.set({ topics: [], loaded: false });
    off = installNotifications();
    await settle();
    expect(app.invoke).not.toHaveBeenCalled();
    store.set({ topics });
    store.set({ loaded: true });
    await settle();
    store.set({ items: [] });
    await settle();
    expect(app.invoke.mock.calls).toEqual([["pending_topic"]]);
    expect(app.opened.mock.calls).toEqual([[1]]);
  });
  it("waits while the first load has failed", async () => {
    app.kept = 1;
    store.set({ topics: [], loaded: true, loadError: "no answer" });
    off = installNotifications();
    await settle();
    expect(app.invoke).not.toHaveBeenCalled();
    store.set({ topics });
    store.set({ loadError: null });
    await settle();
    expect(app.opened.mock.calls).toEqual([[1]]);
  });
  it("opens nothing without a link", async () => {
    off = installNotifications();
    await settle();
    expect(app.invoke).toHaveBeenCalledTimes(1);
    expect(app.opened).not.toHaveBeenCalled();
  });
});
