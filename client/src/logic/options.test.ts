import { afterAll, describe, expect, it } from "vitest";
import type { OptionView } from "../api/types";
import { use } from "../lang";
import fr from "../lang/fr";
import { applyLabel, changeLine, formTitle, hasUnseen, optionRows, savesOf, sections, seenOf, setEvery } from "./options";

const option = (id: string, over: Partial<OptionView> = {}): OptionView => ({ id, group: "Engines", name: id, description: id, default: true, ticked: true, shown: true, unavailable: null, set_by: null, ...over });
const web = { desktop: false, notify: true };
const rows = (options: OptionView[], app = web) => optionRows(options, app);

describe("in French", () => {
  afterAll(() => use("en"));
  it("translates what an option does and when a change applies", () => {
    use("fr", fr);
    const [row] = rows([option("auto", { group: "Knowledge", description: "What a reply asks of you is added to your list; applies at once" })]);
    expect([row.group, row.description]).toEqual(["Connaissances", "Ce qu\u2019une réponse te demande est ajouté à ta liste\u00a0; s\u2019applique tout de suite"]);
  });
});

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
  it("locks only what is not installed, and says why", () => {
    const [here, free] = rows([option("a", { ticked: false, unavailable: "pi is not installed on this computer" }), option("b")]);
    expect(here.locked).toEqual({ tag: "not here", why: "pi is not installed on this computer" });
    expect(free.locked).toBeNull();
  });

  it("locks what a setting of the configuration decides, and names it", () => {
    const [row] = rows([option("usage", { set_by: "NIER_USAGE" })]);
    expect(row.locked).toEqual({ tag: "set by configuration", why: "Set by the configuration (NIER_USAGE)" });
    expect(row.current).toBe(true);
  });

  it("takes notifications from the desktop app itself, and locks them elsewhere", () => {
    const list = [option("notifications", { ticked: null })];
    expect(rows(list, { desktop: true, notify: false })[0]).toMatchObject({ current: false, locked: null });
    expect(rows(list)[0].locked?.tag).toBe("desktop app only");
  });
});

describe("what confirming sends", () => {
  const list = rows([option("seen"), option("changed"), option("unseen", { shown: false }), option("fixed", { shown: false, set_by: "NIER_USAGE" }), option("old-fixed", { set_by: "NIER_USAGE" })]);

  it("sends the unseen and the changed, and only marks what is locked", () => {
    expect(savesOf(list, { changed: false })).toEqual([
      { id: "changed", body: { ticked: false } },
      { id: "unseen", body: { ticked: true } },
      { id: "fixed", body: {} },
    ]);
  });

  it("leaving marks what was shown as seen and changes nothing", () => {
    expect(seenOf(list)).toEqual([
      { id: "unseen", body: {} },
      { id: "fixed", body: {} },
    ]);
  });

  it("the button says what it does", () => {
    expect(applyLabel(list, {})).toBe("Done");
    expect(applyLabel(list, { changed: false })).toBe("Save 1 change");
    expect(applyLabel(list, { changed: false, seen: false })).toBe("Save 2 changes");
  });

  it("counts and names a row that stays ticked with another list", () => {
    expect(applyLabel(list, {}, ["same"])).toBe("Save 1 change");
    expect(changeLine(rows([option("a")]), {}, ["a"])).toBe("Changes: a.");
  });

  it("names what is added and removed", () => {
    expect(changeLine(list, {})).toBe("Nothing changes.");
    expect(changeLine(rows([option("a", { ticked: false }), option("b")]), { a: true, b: false })).toBe("Adds: a. Removes: b.");
  });

  it("all, none and defaults leave the locked rows alone", () => {
    expect(setEvery(list, () => false)).toEqual({ seen: false, changed: false, unseen: false });
  });
});

describe("coding rules in the form", () => {
  const form = rows([option("codex"), option("coding", { ticked: false, default: false }), option("coding-batches", { ticked: false, default: false, shown: false })]);

  it('are never chosen by "All", and are left out by "None"', () => {
    expect(setEvery(form, () => true)).toEqual({ codex: true });
    expect(setEvery(form, () => false)).toEqual({ codex: false, coding: false, "coding-batches": false });
  });
});
