import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item } from "../api/types";

const { answerItem } = vi.hoisted(() => ({ answerItem: vi.fn() }));
vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  answerItem,
}));
vi.mock("./slices/stream", async (orig) => ({ ...(await orig<object>()), refresh: vi.fn() }));

const store = await import("./store");
const actions = await import("./actions");

const card = (id: number) => ({ id, kind: "route", state: "open", closed: null, result: null }) as unknown as Item;
const done = (id: number, name: string) => ({ ...card(id), state: "closed", result: { name } }) as unknown as Item;

beforeEach(() => {
  answerItem.mockReset();
  store.set({ items: [card(1), card(2), card(3)], picks: {}, toast: null });
});

describe("Send all", () => {
  it("sends each card as it stands, oldest first, and leaves the failed one open with its reason", async () => {
    answerItem.mockImplementation(async (id: number) => {
      if (id === 2) throw new Error("that topic is gone");
      return done(id, `t${id}`);
    });
    const failed = await actions.sendAll([{ item: card(3) }, { item: card(1), text: "edited" }, { item: card(2) }]);
    expect(answerItem.mock.calls).toEqual([
      [1, { choice: "send", text: "edited" }],
      [2, { choice: "send" }],
      [3, { choice: "send" }],
    ]);
    expect(Object.keys(failed)).toEqual(["2"]);
    expect(failed[2]).toContain("that topic is gone");
    const open = store.getState().items.filter((i) => i.state === "open");
    expect(open.map((i) => i.id)).toContain(2);
    expect(store.getState().picks[2]).toBeUndefined();
  });
});
