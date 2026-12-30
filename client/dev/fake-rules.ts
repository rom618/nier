import type { ToldIn, ToldRule } from "../src/api/types";

const rule = (id: string, kind: ToldRule["kind"], title: string, order: number, from: string, bytes: number, text: string): ToldRule => ({ id, kind, title, order, from, bytes, text, always: kind === "topic" || kind === "needed", on: kind !== "coding", why: "", tick: false, depends: [], unavailable: null, new_text: null });
const needed = (id: string, title: string, bytes: number) => rule(id, "needed", title, 2, "Nier, needed", bytes, `${title}: what Nier sends for it.`);
const habit = (id: string, title: string, bytes: number, text: string) => rule(id, "habit", title, 4, "Nier, habit", bytes, text);

const coding = (id: string, title: string, why: string, tick: boolean, over: Partial<ToldRule> = {}): ToldRule => ({ ...rule(id, "coding", title, 4, "Nier, coding", 250, `${title}: what the agent reads.`), why, tick, ...over });

const fresh = (): ToldRule[] => [
  rule("topic-1", "topic", "Grams, not cups", 1, "Topic recipe-box", 96, "Grams, not cups."),
  rule("topic-2", "topic", "Kilometres, map colours", 1, "Topic trail-map", 140, "Kilometres, map colours."),
  needed("nier", "What Nier is, and its tools", 4100),
  needed("folders", "Topic folders", 1800),
  needed("tasks", "Task list", 900),
  needed("list", "The person's list", 1600),
  habit("questions", "Questions", 800, "Before asking the user anything, look first."),
  habit("quiet-list", "Short list for you", 1210, "By default nothing goes to their Later list."),
  habit("shared-builds", "One shared build folder", 56, "give coders one shared target folder instead of one each"),
  coding("plan-first", "Plan before code", "The steps and their tests are written and shown first", true),
  coding("own-files", "Delete only what is yours", "An agent removes only the files it made", true),
  coding("review", "Review before merging", "Someone who did not write the change reads it all", true),
  coding("ui-proof", "Show screen changes in pictures", "You see the result without opening it", true),
  coding("model-roles", "The right model for each job", "One plans, one codes, one gathers facts", false, { depends: ["plan-first"], unavailable: { tag: "choose the models first", why: "Nier does not use a model for each job yet" } }),
  coding("follow-plan", "The coder follows the plan", "It stops and says so when the plan looks wrong", false, { depends: ["plan-first"] }),
  coding("batches", "Test and deliver in batches", "The full tests run once for several changes", false),
];

export const fakeRules = { list: fresh(), saved: [] as { id: string; body: ToldIn }[] };

export function resetRules() {
  Object.assign(fakeRules, { list: fresh(), saved: [] });
}

export const readRules = (): [number, unknown] => [200, { rules: fakeRules.list }];

export function saveFakeRule(id: string, body: Record<string, unknown>): [number, unknown] {
  const r = fakeRules.list.find((x) => x.id === id);
  if (!r || r.always) return [404, { error: "not found" }];
  r.on = body.on === true;
  if (r.on) for (const x of fakeRules.list) if (r.depends.includes(x.id)) x.on = true;
  if (!r.on) for (const x of fakeRules.list) if (x.depends.includes(r.id)) x.on = false;
  fakeRules.saved.push({ id, body: { on: r.on } });
  return readRules();
}
