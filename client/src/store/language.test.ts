import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";
import { use } from "../lang";
import fr from "../lang/fr";

const { sendMessage, answerItem } = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", { getElementById: () => ({ focus: () => undefined }), querySelector: () => null });
  return { sendMessage: vi.fn(), answerItem: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage, answerItem }));

const store = await import("./store");
const actions = await import("./actions");

const MARK = "\u200b";
const marked = Object.fromEntries(Object.keys(fr).map((k) => [k, MARK + k + MARK]));

const base = { topic_id: 46, thread_id: 46, blocking: true, state: "open", choices: [], allow_other: true, created: 1, text: "Ask", short: "ask" };
const item = (id: number, more: object) => ({ ...base, id, ...more }) as unknown as Item;
const question = item(10, { kind: "question", questions: [{ question: "Color?", header: "Color", options: [{ label: "green" }, { label: "blue" }] }] });
const topic = { id: 46, name: "t", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;
const sent = () => JSON.stringify([answerItem.mock.calls, sendMessage.mock.calls]);
const flush = () => new Promise((done) => setTimeout(done, 0));

beforeEach(() => {
  use("fr", marked);
  sendMessage.mockReset().mockReturnValue(new Promise(() => {}));
  answerItem.mockReset().mockReturnValue(new Promise(() => {}));
  store.set({ topics: [topic], current: 46, items: [], events: {}, forms: {}, sending: {}, typedAt: {}, formHold: {}, picks: {}, toast: null });
});

afterAll(() => use("en"));

describe("a translated label never reaches the server", () => {
  it("answers a question with the words of its option", async () => {
    actions.applyItem(question);
    actions.promptSelect(0);
    void actions.sendAnswers();
    await flush();
    expect(answerItem).toHaveBeenCalled();
    expect(sent()).toContain("green");
    expect(sent()).not.toContain(MARK);
  });

  it("answers Chat about this and a refusal in English or by id", async () => {
    actions.applyItem(question);
    void actions.promptChat(store.getState().items.length ? (await import("./selectors")).blockersOf(store.getState(), 46)[0] : question);
    actions.applyItem(item(11, { kind: "permission", created: 2 }));
    void actions.pickItem(item(12, { kind: "proposal", blocking: false }), 1, "");
    await flush();
    actions.denyPrompt(true);
    await flush();
    expect(answerItem.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(sent()).not.toContain(MARK);
  });
});
