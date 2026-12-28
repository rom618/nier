import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";
import { formId, takesNote } from "../logic/promptForm";

const { answerItem, focused } = vi.hoisted(() => {
  const focused: string[] = [];
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", { getElementById: (id: string) => ({ focus: () => focused.push(id) }), querySelector: () => null });
  return { answerItem: vi.fn(), focused };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), answerItem }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const apiClient = await import("../api/client");
const { promptKey } = await import("../keyboard");

const base = { topic_id: 46, thread_id: 46, blocking: true, state: "open", choices: [], allow_other: true };
const form = (id: number, ...names: string[]): Item =>
  ({ ...base, id, created: id, kind: "question", text: "Ask", short: "ask", questions: names.map((n) => ({ question: `${n}?`, header: n, options: [{ label: `${n}1` }, { label: `${n}2` }] })) }) as unknown as Item;
const decision = (id: number): Item => ({ ...base, id, created: id, kind: "question", text: "Ship?", short: "Ship?", choices: [{ id: "yes", label: "Yes" }] }) as unknown as Item;
const permission = (id: number): Item =>
  ({ ...base, id, created: id, kind: "permission", text: "Run", short: "Run", allow_other: false, choices: [{ id: "allow", label: "Allow" }, { id: "deny", label: "Deny" }] }) as unknown as Item;
const script = (id: number): Item => ({ ...base, id, created: id, kind: "script", text: "s", short: "s" }) as unknown as Item;
const topic = { id: 46, name: "t", threads: [{ id: 46, topic_id: 46 }, { id: 47, topic_id: 46 }] } as unknown as Topic;

const A = form(10, "Color", "Size");
const B = form(20, "Shape", "Fruit");

const draft = () => store.getState().forms[46]?.note;
const sent = () => answerItem.mock.calls.map(([id, body]) => [id, body]);
const flush = () => new Promise((r) => setTimeout(r, 5));
const list = () => selectors.blockersOf(store.getState(), 46);
const review = () => actions.promptTab(list().length);
const pickFirst = (...indexes: number[]) => {
  for (const i of indexes) {
    actions.promptTab(i);
    actions.promptSelect(0);
  }
  review();
};

function show(...items: Item[]) {
  store.set({ topics: [topic], current: 46, items, events: {}, forms: {}, sending: {}, toast: null });
}

beforeEach(() => {
  focused.length = 0;
  answerItem.mockReset().mockImplementation(async (id: number) => {
    const item = store.getState().items.find((i) => i.id === id)!;
    return { ...item, state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } };
  });
  show(A, B);
});

describe("UC-forms-12: the note is a draft until it is sent", () => {
  it("survives the tabs, another thread and Cancel, which sends nothing of it", async () => {
    review();
    actions.promptNote("zebra");
    actions.promptTab(0);
    review();
    expect(draft()).toBe("zebra");
    store.set({ current: 47 });
    store.set({ current: 46 });
    expect(draft()).toBe("zebra");
    actions.denyPrompt(true);
    await flush();
    expect(sent()).toEqual([
      [10, { answers: {} }],
      [20, { answers: {} }],
    ]);
    expect(draft()).toBe("zebra");
  });

  it("goes once, with the last form sent, and is cleared", async () => {
    pickFirst(0, 1, 2, 3);
    actions.promptNote("  zebra\nstripes  ");
    await actions.sendAnswers();
    expect(sent()).toEqual([
      [10, { answers: { "Color?": "Color1", "Size?": "Size1" } }],
      [20, { answers: { "Shape?": "Shape1", "Fruit?": "Fruit1" }, note: "zebra\nstripes" }],
    ]);
    expect(draft()).toBeUndefined();
  });

  it("comes back when the answer that carried it was not sent", async () => {
    answerItem.mockRejectedValue(new apiClient.ApiError(500, "boom"));
    pickFirst(0, 1);
    actions.promptNote("zebra");
    await actions.sendAnswers();
    expect(draft()).toBe("zebra");
  });

  it("ignores a blank note", async () => {
    pickFirst(0, 1);
    actions.promptNote(" \n ");
    await actions.sendAnswers();
    expect(sent()).toEqual([[10, { answers: { "Color?": "Color1", "Size?": "Size1" } }]]);
  });
});

describe("UC-forms-12: a note with no answer", () => {
  it("submits, and declines the last form with it", async () => {
    review();
    actions.promptNote("let's talk");
    actions.promptSubmit();
    await flush();
    expect(sent()).toEqual([[20, { answers: {}, note: "let's talk" }]]);
    expect(draft()).toBeUndefined();
  });

  it("submits nothing without a note", async () => {
    review();
    actions.promptSubmit();
    await flush();
    expect(sent()).toEqual([]);
    expect(store.getState().forms[46].idx).toBe(0);
  });

  it("leaves a half answered form alone", async () => {
    pickFirst(2);
    actions.promptNote("zebra");
    await actions.sendAnswers();
    expect(sent()).toEqual([[10, { answers: {}, note: "zebra" }]]);
  });

  it("still asks for the rest of a half answered form", async () => {
    pickFirst(0);
    actions.promptNote("zebra");
    actions.promptSubmit();
    await flush();
    expect(sent()).toEqual([]);
    expect(store.getState().forms[46].idx).toBe(1);
  });

  it("is the answer of Nier's own question", async () => {
    show(decision(30), permission(31));
    pickFirst(1);
    actions.promptNote("zebra");
    await actions.sendAnswers();
    expect(sent()).toEqual([
      [31, { choice: "allow" }],
      [30, { note: "zebra" }],
    ]);
  });
});

describe("UC-forms-12: Nier's own questions", () => {
  it("get the note as also, on the last one sent, never on a permission", async () => {
    show(decision(30), decision(31), permission(32));
    pickFirst(0, 1, 2);
    actions.promptNote("zebra");
    await actions.sendAnswers();
    expect(sent()).toEqual([
      [30, { choice: "yes" }],
      [31, { choice: "yes", also: "zebra" }],
      [32, { choice: "allow" }],
    ]);
  });

  it("get it after the forms when both wait", async () => {
    show(A, decision(30));
    pickFirst(0, 1, 2);
    actions.promptNote("zebra");
    await actions.sendAnswers();
    expect(sent()).toEqual([
      [10, { answers: { "Color?": "Color1", "Size?": "Size1" } }],
      [30, { choice: "yes", also: "zebra" }],
    ]);
  });
});

describe("UC-forms-12: where there is no box", () => {
  it("shows it only on a Review holding a question or to-do", () => {
    show(permission(30), script(31));
    expect(takesNote(list())).toBe(false);
    show(permission(30), decision(31));
    expect(takesNote(list())).toBe(true);
    show(decision(30));
    expect(takesNote(list())).toBe(false);
  });

  it("does not add a draft to a lone question", async () => {
    review();
    actions.promptNote("zebra");
    store.set({ items: [decision(30)] });
    actions.promptClamp();
    actions.promptPick(0);
    await flush();
    expect(sent()).toEqual([[30, { choice: "yes" }]]);
    expect(draft()).toBe("zebra");
  });

  it("holds a one question form for the Review while a note waits", async () => {
    show(form(5, "Only"), A);
    review();
    actions.promptNote("zebra");
    actions.promptTab(0);
    actions.promptPick(0);
    await flush();
    expect(sent()).toEqual([]);
    expect(store.getState().forms[46].idx).toBe(1);
    expect(store.getState().forms[46].answers[formId(5, 0)].sel).toBe(0);
  });
});

async function press(key: string, shiftKey = false) {
  const taken = promptKey({ key, shiftKey, ctrlKey: false, metaKey: false, altKey: false, target: { tagName: "TEXTAREA", classList: { contains: () => false } }, preventDefault: () => {} } as unknown as KeyboardEvent);
  await flush();
  return taken;
}

describe("UC-forms-12: keys in the box", () => {
  beforeEach(() => {
    pickFirst(0, 1);
    actions.promptNote("zebra");
  });

  it("types digits, arrows, Space and Shift+Enter", async () => {
    for (const key of ["1", "2", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", " "]) expect(await press(key), key).toBe(false);
    expect(await press("Enter", true)).toBe(false);
    expect(sent()).toEqual([]);
    expect(store.getState().forms[46].rcur).toBeUndefined();
  });

  it("submits on Enter, even with a row under the review cursor", async () => {
    actions.promptReviewMove(1);
    expect(await press("Enter")).toBe(true);
    expect(sent()).toEqual([[10, { answers: { "Color?": "Color1", "Size?": "Size1" }, note: "zebra" }]]);
  });

  it("leaves the box on Tab and Shift+Tab, staying on the Review", async () => {
    for (const shift of [false, true]) {
      focused.length = 0;
      expect(await press("Tab", shift)).toBe(true);
      expect(focused).toEqual(["prompt"]);
      expect(store.getState().forms[46].idx).toBe(4);
    }
  });
});

async function pressCard(...keys: string[]) {
  for (const key of keys) promptKey({ key, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, target: { tagName: "DIV", classList: { contains: () => false } }, preventDefault: () => {} } as unknown as KeyboardEvent);
  await flush();
}

describe("UC-forms-12: keys on the Review", () => {
  const both = [[10, { answers: { "Color?": "Color1", "Size?": "Size1" } }]];
  beforeEach(() => {
    show(A);
    pickFirst(0, 1);
    review();
  });

  it("sends on 1 wherever the cursor is", async () => {
    await pressCard("ArrowDown", "ArrowDown", "1");
    expect(sent()).toEqual(both);
  });

  it("sends on Enter at the start, and after walking round to Submit answers", async () => {
    await pressCard("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "Enter");
    expect(sent()).toEqual(both);
  });

  it("opens the answer under the cursor on Enter", async () => {
    await pressCard("ArrowUp", "Enter");
    expect(sent()).toEqual([]);
    expect(store.getState().forms[46].idx).toBe(1);
  });

  it("cancels on Enter with the cursor on Cancel", async () => {
    await pressCard("ArrowDown", "Enter");
    expect(sent()).toHaveLength(1);
    expect(sent()).not.toEqual(both);
  });
});
