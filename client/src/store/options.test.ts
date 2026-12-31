import { beforeEach, describe, expect, it, vi } from "vitest";

const { getOptions, saveOption, getUsage, getEngines } = vi.hoisted(() => {
  const data = new Map<string, string>();
  const storage = { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k) };
  vi.stubGlobal("window", Object.assign(new EventTarget(), { localStorage: storage }));
  vi.stubGlobal("localStorage", storage);
  vi.stubGlobal("document", { documentElement: { setAttribute: () => {}, removeAttribute: () => {}, toggleAttribute: () => {}, style: { setProperty: () => {}, removeProperty: () => {} } } });
  return { getOptions: vi.fn(), saveOption: vi.fn(), getUsage: vi.fn(), getEngines: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), getOptions, saveOption, getUsage, getEngines }));

const store = await import("./store");

const unseen = { options: [{ description: "d", id: "a", shown: false }, { description: "d", id: "b", shown: false }] };
const fresh = async () => {
  vi.resetModules();
  const s = await import("./store");
  return { s, options: await import("./options") };
};

beforeEach(() => {
  getOptions.mockReset();
  saveOption.mockReset().mockResolvedValue({ options: [] });
  getUsage.mockReset().mockResolvedValue({ engines: [] });
  getEngines.mockReset().mockResolvedValue([]);
  store.resetStore();
});

describe("offerOptions", () => {
  it("opens the form once when an option is unseen", async () => {
    const { s, options } = await fresh();
    getOptions.mockResolvedValue(unseen);
    await options.offerOptions();
    expect(s.getState().modal).toBe("options");
    s.set({ modal: null });
    await options.offerOptions();
    expect(s.getState().modal).toBeNull();
  });

  it("stays closed when everything was seen, and on a read-only view", async () => {
    const { s, options } = await fresh();
    s.set({ readOnly: true });
    await options.offerOptions();
    expect(getOptions).not.toHaveBeenCalled();
    s.set({ readOnly: false });
    getOptions.mockResolvedValue({ options: [{ description: "d", id: "a", shown: true }] });
    await options.offerOptions();
    expect(s.getState().modal).toBeNull();
  });

  it("is never offered on a paired phone, which the server refuses", async () => {
    const { s, options } = await fresh();
    s.set({ phone: true });
    getOptions.mockResolvedValue(unseen);
    await options.offerOptions();
    expect(getOptions).not.toHaveBeenCalled();
    expect(s.getState().modal).toBeNull();
  });

  it("stays closed when fewer than two choices can be made here", async () => {
    const { s, options } = await fresh();
    getOptions.mockResolvedValue({ options: [{ description: "d", id: "a", shown: false }, { description: "d", id: "b", shown: false, unavailable: "not installed" }, { description: "d", id: "usage", shown: false, set_by: "NIER_USAGE" }, { description: "d", id: "notifications", shown: false }] });
    await options.offerOptions();
    expect(s.getState().modal).toBeNull();
  });

  it("opening by itself waits for the same quiet time in the message box as a question form", async () => {
    const { s, options } = await fresh();
    const { FORM_TYPING_QUIET_MS } = await import("../logic/formHold");
    vi.useFakeTimers();
    getOptions.mockResolvedValue(unseen);
    s.set({ typedAt: { 7: Date.now() } });
    await options.offerOptions();
    expect(s.getState().modal).toBeNull();
    await vi.advanceTimersByTimeAsync(FORM_TYPING_QUIET_MS - 1000);
    s.set({ typedAt: { 7: Date.now() } });
    await vi.advanceTimersByTimeAsync(FORM_TYPING_QUIET_MS - 1000);
    expect(s.getState().modal).toBeNull();
    await vi.advanceTimersByTimeAsync(2000);
    expect(s.getState().modal).toBe("options");
    expect(options.openedByItself()).toBe(true);
    options.closeOptions();
    expect([s.getState().modal, options.openedByItself()]).toEqual([null, false]);
    vi.useRealTimers();
  });

  it("tries again after a failed read", async () => {
    const { s, options } = await fresh();
    getOptions.mockRejectedValueOnce(new Error("down")).mockResolvedValue(unseen);
    await expect(options.offerOptions()).rejects.toThrow("down");
    await options.offerOptions();
    expect(s.getState().modal).toBe("options");
  });
});

describe("saveOptions", () => {
  it("writes the notification choice to this app's preference, once the server has it", async () => {
    const { s, options } = await fresh();
    await options.saveOptions([{ id: "notifications", body: { ticked: false } }]);
    expect(s.getState().prefs.notify).toBe(false);
  });

  it("keeps the preference when the server refuses", async () => {
    const { s, options } = await fresh();
    saveOption.mockRejectedValue(new Error("busy"));
    await expect(options.saveOptions([{ id: "notifications", body: { ticked: false } }])).rejects.toThrow("busy");
    expect(s.getState().prefs.notify).toBe(true);
  });

  it("reads the usage again once its choice is saved, and leaves a Stats page that is off", async () => {
    const { s, options } = await fresh();
    s.set({ view: "stats" });
    getUsage.mockResolvedValue({ engines: [], off: true });
    await options.saveOptions([{ id: "usage", body: { ticked: false } }]);
    expect(s.getState().usage.off).toBe(true);
    expect(s.getState().view).toBe("chat");
  });

  it("reads the engines again once a choice is saved", async () => {
    const { s, options } = await fresh();
    getEngines.mockResolvedValue([{ name: "codex", switched_off: true }]);
    await options.saveOptions([{ id: "codex", body: { ticked: false } }]);
    expect(s.getState().engines.codex.switched_off).toBe(true);
  });
});
