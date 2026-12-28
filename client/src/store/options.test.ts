import { beforeEach, describe, expect, it, vi } from "vitest";

const { getOptions, saveOption } = vi.hoisted(() => {
  const data = new Map<string, string>();
  const storage = { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k) };
  vi.stubGlobal("window", Object.assign(new EventTarget(), { localStorage: storage }));
  vi.stubGlobal("localStorage", storage);
  vi.stubGlobal("document", { documentElement: { setAttribute: () => {}, removeAttribute: () => {}, toggleAttribute: () => {}, style: { setProperty: () => {}, removeProperty: () => {} } } });
  return { getOptions: vi.fn(), saveOption: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), getOptions, saveOption }));

const store = await import("./store");

const unseen = { options: [{ id: "a", shown: false }] };
const fresh = async () => {
  vi.resetModules();
  const s = await import("./store");
  return { s, options: await import("./options") };
};

beforeEach(() => {
  getOptions.mockReset();
  saveOption.mockReset().mockResolvedValue({ options: [] });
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
    getOptions.mockResolvedValue({ options: [{ id: "a", shown: true }] });
    await options.offerOptions();
    expect(s.getState().modal).toBeNull();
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
});
