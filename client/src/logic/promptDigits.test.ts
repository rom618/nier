import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Thread, Topic } from "../api/types";
import { formId, initialForm, type FormState } from "./promptForm";

const { answerItem } = vi.hoisted(() => ({ answerItem: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), answerItem }));

const store = await import("../store/store");
const { promptKey } = await import("../keyboard");

const TOPIC = 1;
const base = { topic_id: TOPIC, thread_id: 1, blocking: true, created: 1, text: "x", short: "x" };
const question = { ...base, id: 10, kind: "question", choices: [], allow_other: true, questions: [{ question: "Which color?", header: "Color", options: [{ label: "Red" }, { label: "Blue" }] }] } as unknown as Item;
const pair = { ...question, id: 11, questions: [{ question: "Which color?", header: "Color", options: [{ label: "Red" }] }, { question: "Which size?", header: "Size", options: [{ label: "Big" }] }] } as unknown as Item;
const permission = {
  ...base,
  id: 20,
  kind: "permission",
  cmd: "mkdir x",
  tool: { name: "Bash", input: {} },
  choices: [
    { id: "allow", label: "Allow" },
    { id: "allow_always", label: "Allow always" },
    { id: "deny", label: "Deny" },
  ],
} as unknown as Item;

const thread = { id: 1, topic_id: TOPIC, parent_thread_id: null, title: "t", base: "active", state: "idle", last_line: "", depth: 0, archived: false, last_activity: 1, engine: "claude-code" } as unknown as Thread;
const topic = { id: TOPIC, name: "t", state: "active", goal: "", threads: [thread] } as unknown as Topic;

function show(item: Item, form: FormState = initialForm()) {
  store.set({ topics: [topic], current: 1, items: [item], sending: {}, forms: { [TOPIC]: form }, workers: {}, turn: {} });
}

async function press(key: string, code?: string) {
  promptKey({ key, code, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, target: { tagName: "DIV", classList: { contains: () => false } }, preventDefault: () => {} } as unknown as KeyboardEvent);
  await new Promise((r) => setTimeout(r, 5));
}

const sent = () => answerItem.mock.calls.map(([, body]) => body);

beforeEach(() => {
  (globalThis as { document?: unknown }).document = { getElementById: () => null, querySelector: () => null };
  answerItem.mockReset().mockImplementation(async (id: number) => ({ ...store.getState().items.find((i) => i.id === id), closed: { line: "", fail: false, blocking: true, log: [] } }));
});

describe("number keys of a French keyboard on the prompt", () => {
  it("3 refuses a permission, and Enter never allows it after", async () => {
    show(permission);
    await press('"', "Digit3");
    await press("Enter");
    expect(sent().map((b) => b.choice)).toEqual(["deny"]);
  });

  // accented key on purpose: AZERTY layout
  it("2 picks the second choice of a question and types nothing", async () => {
    show(question);
    await press("é", "Digit2");
    expect(sent()).toHaveLength(1);
    expect(Object.values(sent()[0].answers)).toEqual(["Blue"]);
    expect(JSON.stringify(store.getState().forms[TOPIC] ?? {})).not.toContain("é");
  });

  it("1 sends and 2 cancels on the review page", async () => {
    const review: FormState = { idx: 2, answers: { [formId(11, 0)]: { sel: 0 }, [formId(11, 1)]: { sel: 0 } } };
    show(pair, review);
    await press("&", "Digit1");
    expect(sent().map((b) => Object.values(b.answers))).toEqual([["Red", "Big"]]);
    answerItem.mockClear();
    show(pair, review);
    await press("é", "Digit2");
    expect(sent().map((b) => b.answers)).toEqual([{}]);
  });
});
