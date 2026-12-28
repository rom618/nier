import { describe, expect, it } from "vitest";
import type { OptionView } from "../api/types";
import { changeLine, formTitle, hasUnseen, optionRows, savesOf, sections, setEvery } from "./options";

const option = (id: string, over: Partial<OptionView> = {}): OptionView => ({ id, group: "Engines", name: id, description: id, default: true, ticked: true, shown: true, unavailable: null, applies: true, ...over });
const web = { desktop: false, notify: true };
const rows = (options: OptionView[], app = web) => optionRows(options, app);

describe("when the form opens", () => {
  it("opens only while an option was never seen", () => {
    expect(hasUnseen([option("a"), option("b")])).toBe(false);
    expect(hasUnseen([option("a"), option("b", { shown: false })])).toBe(true);
  });

  it("marks nothing new at the first form, and only the unseen ones afterwards", () => {
    const first = rows([option("a", { shown: false }), option("b", { shown: false })]);
    expect(first.map((r) => r.isNew)).toEqual([false, false]);
    expect(formTitle(first)).toBe("Choose your options");
    const later = rows([option("a"), option("b", { shown: false, group: "Comfort" })]);
    expect(later.map((r) => r.isNew)).toEqual([false, true]);
    expect(formTitle(later)).toBe("New options");
    expect(sections(later).map((s) => [s.title, s.rows.map((r) => r.id)])).toEqual([["New", ["b"]], ["Engines", ["a"]]]);
    expect(formTitle(rows([option("a")]))).toBe("Options");
  });
});

describe("what a row shows", () => {
  it("locks what cannot be switched, and says why", () => {
    const [here, later] = rows([option("a", { ticked: false, unavailable: "Windows runs Claude Code only" }), option("b", { applies: false })]);
    expect(here.locked).toEqual({ tag: "not here", why: "Windows runs Claude Code only" });
    expect(later.locked?.tag).toBe("not yet");
    expect(later.current).toBe(true);
    const unsent = { ...option("c"), applies: undefined as unknown as boolean };
    expect(rows([unsent])[0].locked?.tag).toBe("not yet");
  });

  it("takes notifications from the desktop app itself, and locks them elsewhere", () => {
    const list = [option("notifications", { ticked: null, applies: false })];
    expect(rows(list, { desktop: true, notify: false })[0]).toMatchObject({ current: false, locked: null });
    expect(rows(list)[0].locked?.tag).toBe("desktop app only");
  });
});

describe("what confirming sends", () => {
  const list = rows([option("seen"), option("changed"), option("unseen", { shown: false }), option("fixed", { shown: false, applies: false }), option("old-fixed", { applies: false })]);

  it("sends the unseen and the changed, and only marks what is locked", () => {
    expect(savesOf(list, { changed: false })).toEqual([
      { id: "changed", body: { ticked: false } },
      { id: "unseen", body: { ticked: true } },
      { id: "fixed", body: {} },
    ]);
  });

  it("names what is added and removed", () => {
    expect(changeLine(list, {})).toBe("Nothing changes.");
    expect(changeLine(rows([option("a", { ticked: false }), option("b")]), { a: true, b: false })).toBe("Adds: a. Removes: b.");
  });

  it("all, none and defaults leave the locked rows alone", () => {
    expect(setEvery(list, () => false)).toEqual({ seen: false, changed: false, unseen: false });
  });
});
