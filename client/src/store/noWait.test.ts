import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";
import { formId, reviewCursor } from "../logic/promptForm";

const { sendMessage, answerItem } = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", { getElementById: () => ({ focus: () => undefined }), querySelector: () => null });
  return { sendMessage: vi.fn(), answerItem: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage, answerItem }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const { promptKey } = await import("../keyboard");

const base = { topic_id: 46, thread_id: 46, blocking: true, state: "open", choices: [], allow_other: true };
const form = (id: number, noWait: boolean, ...names: string[]): Item =>
  ({ ...base, id, created: id, kind: "question", text: "Ask", short: "ask", ...(noWait ? { no_wait: true } : {}), questions: names.map((n) => ({ question: `${n}?`, header: n, options: [{ label: `${n}1` }, { label: `${n}2` }] })) }) as unknown as Item;
const topic = { id: 46, name: "t", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;

const list = () => selectors.blockersOf(store.getState(), 46);
const shown = () => [...new Set(list().map((i) => i.form?.parent ?? i.id))];
const flush = () => vi.advanceTimersByTimeAsync(0);
const at = (ms: number) => {
  vi.setSystemTime(ms);
  actions.releaseHeldForms();
};
const current = () => {
  const form = selectors.formPlaced(store.getState(), 46);
  return { id: list()[form.idx]?.id, idx: form.idx, form };
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  sendMessage.mockReset().mockReturnValue(new Promise(() => {}));
  answerItem.mockReset().mockImplementation(async (id: number) => ({ ...store.getState().items.find((i) => i.id === id)!, state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } }));
  store.set({ topics: [topic], current: 46, items: [], events: {}, forms: {}, sending: {}, typedAt: {}, formHold: {}, toast: null });
});

afterEach(() => vi.useRealTimers());

const typingThenTwoQuestions = () => {
  actions.noteTyping(46, "stop, use green");
  actions.applyItem(form(10, true, "Color", "Size"));
  actions.applyItem(form(20, true, "Shape"));
};

describe("UC-takeover-3: a message never closes a question sent without waiting", () => {
  it("shows both questions, open, 10 s after the last key when a message was sent meanwhile", async () => {
    typingThenTwoQuestions();
    expect(shown()).toEqual([]);
    vi.setSystemTime(3000);
    actions.sendComposer("stop, use green", false);
    await flush();
    expect(store.getState().sending).toEqual({});
    expect(sendMessage.mock.calls[0][1]).not.toHaveProperty("unseen");
    at(12999);
    expect(shown()).toEqual([]);
    at(13000);
    expect(shown()).toEqual([10, 20]);
  });

  it("keeps a form already on screen on screen when a message is sent", () => {
    actions.applyItem(form(10, true, "Color"));
    actions.sendComposer("carry on", false);
    expect(shown()).toEqual([10]);
  });

  it("keeps held questions hidden while the box is emptied and typed again", () => {
    typingThenTwoQuestions();
    vi.setSystemTime(2000);
    actions.noteTyping(46, "");
    at(2001);
    expect(shown()).toEqual([]);
    at(12000);
    expect(shown()).toEqual([10, 20]);
  });
});

describe("UC-takeover-9: a message closes a waiting form, and says when it was never seen", () => {
  it("names the hidden form to the server", async () => {
    actions.noteTyping(46, "use green");
    actions.applyItem(form(30, false, "Color"));
    actions.sendComposer("use green", false);
    await flush();
    expect(sendMessage.mock.calls[0][1]).toMatchObject({ unseen: [30] });
    expect(shown()).toEqual([]);
  });

  it("shows the form asked again at once: the one just closed does not keep the clock running", async () => {
    actions.noteTyping(46, "use green");
    actions.applyItem(form(30, false, "Color"));
    actions.sendComposer("use green", false);
    await flush();
    actions.applyItem(form(31, false, "Color"));
    expect(shown()).toEqual([31]);
  });

  it("names nothing when the form was on screen", async () => {
    actions.applyItem(form(30, false, "Color"));
    actions.sendComposer("use green", false);
    await flush();
    expect(sendMessage.mock.calls[0][1]).not.toHaveProperty("unseen");
  });
});

describe("UC-forms-14: a new form never moves what is being filled in", () => {
  it("keeps the question, the picks and the typed text when a second form arrives", () => {
    actions.applyItem(form(10, true, "Color", "Size"));
    actions.promptSelect(0);
    actions.promptTab(1);
    actions.promptFree(formId(10, 1), "xl");
    const before = current();
    actions.applyItem(form(20, true, "Shape"));
    expect(current()).toMatchObject({ id: before.id, idx: 1 });
    expect(current().form.answers).toEqual(before.form.answers);
  });

  it("stays on the Review, with its note, when a form arrives", () => {
    actions.applyItem(form(10, true, "Color", "Size"));
    actions.promptTab(list().length);
    actions.promptNote("after lunch");
    actions.applyItem(form(20, true, "Shape"));
    expect(current().idx).toBe(list().length);
    expect(current().form.note).toBe("after lunch");
  });

  it("stays on the same question when an earlier form is withdrawn", () => {
    actions.applyItem(form(10, true, "Color", "Size"));
    actions.applyItem(form(20, true, "Shape", "Fruit"));
    actions.promptTab(3);
    actions.applyItem({ ...form(10, true, "Color", "Size"), state: "dismissed" });
    expect(current()).toMatchObject({ id: formId(20, 1), idx: 1 });
  });

  it("submit sends the complete form alone, whichever one is half filled", async () => {
    for (const [full, half] of [
      [10, 20],
      [20, 10],
    ]) {
      answerItem.mockClear();
      store.set({ items: [], forms: {}, sending: {} });
      actions.applyItem(form(10, true, "Color", "Size"));
      actions.applyItem(form(20, true, "Shape", "Fruit"));
      const first = list().findIndex((i) => i.form!.parent === full);
      for (const i of [first, first + 1, list().findIndex((x) => x.form!.parent === half)]) {
        actions.promptTab(i);
        actions.promptSelect(0);
      }
      actions.promptTab(list().length);
      actions.promptSubmit();
      await flush();
      expect(answerItem.mock.calls.map((c) => c[0])).toEqual([full]);
      expect(shown()).toEqual([half]);
    }
  });
});

describe("UC-forms-14 with the Review keys: the cursor stays on Submit or Cancel and 1 sends", () => {
  const review = () => {
    actions.applyItem(form(10, true, "Color", "Size"));
    actions.promptSelect(0);
    actions.promptTab(1);
    actions.promptSelect(0);
    actions.promptTab(list().length);
  };
  const cursor = () => reviewCursor(current().form, list().length) - list().length;
  const press = (key: string) => promptKey({ key, code: key === "1" ? "Digit1" : key, target: null, preventDefault: () => undefined } as unknown as KeyboardEvent);

  it("starts on Submit, and 1 sends the complete form when another one waits half filled", async () => {
    review();
    actions.applyItem(form(20, true, "Shape", "Fruit"));
    expect(cursor()).toBe(0);
    press("1");
    await flush();
    expect(answerItem.mock.calls.map((c) => c[0])).toEqual([10]);
  });

  it("stays on the Submit or Cancel row it walked to when a form arrives", () => {
    for (const [keys, row] of [
      [["ArrowDown", "ArrowUp"], 0],
      [["ArrowDown"], 1],
    ] as const) {
      store.set({ items: [], forms: {}, sending: {} });
      review();
      keys.forEach(press);
      expect(cursor()).toBe(row);
      actions.applyItem(form(20, true, "Shape"));
      expect(cursor()).toBe(row);
    }
  });
});

const own = { sel: 2, free: "my own words" };
const typed = () => store.set({ forms: { 46: { idx: 0, answers: Object.fromEntries(list().map((i) => [i.id, own])) } } });
const answered = () => Object.keys(store.getState().forms[46]?.answers ?? {}).map(Number).sort((a, b) => a - b);
const refused = (...ids: number[]) =>
  answerItem.mockImplementation(async (id: number) => {
    if (ids.includes(id)) throw new Error("offline");
    return { ...store.getState().items.find((i) => i.id === id)!, state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } };
  });

describe("answers that could not be sent stay in their form", () => {
  it("gives back the answers of the form that failed, and only those", async () => {
    actions.applyItem(form(10, false, "Color", "Size"));
    actions.applyItem(form(20, false, "Shape"));
    typed();
    refused(20);
    await actions.sendAnswers();
    expect(answered()).toEqual([formId(20, 0)]);
    expect(store.getState().forms[46].answers[formId(20, 0)]).toEqual(own);
  });

  it("keeps the answer of a form that sends on its own", async () => {
    actions.applyItem(form(10, false, "Color"));
    actions.applyItem(form(20, false, "Shape"));
    refused(10);
    promptKey({ key: "1", code: "Digit1", target: null, preventDefault: () => {} } as unknown as KeyboardEvent);
    await flush();
    expect(answered()).toEqual([formId(10, 0)]);
  });

  it("keeps what was typed when Chat about this could not be sent", async () => {
    actions.applyItem(form(10, false, "Color", "Size"));
    typed();
    refused(10);
    await actions.promptChat(list()[0]);
    expect(answered()).toEqual([formId(10, 1), formId(10, 0)]);
  });
});

describe("a new form after the last one is gone", () => {
  it("opens on its first question, not on the Review page", () => {
    actions.applyItem(form(10, true, "Color", "Size"));
    actions.promptTab(2);
    expect(current().form.review).toBe(true);
    actions.applyItem({ ...form(10, true, "Color", "Size"), state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } } as Item);
    actions.applyItem(form(20, true, "Shape", "Weight"));
    expect(current().idx).toBe(0);
    expect(current().form.review).toBeUndefined();
  });
});
