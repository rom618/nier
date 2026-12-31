import type { Item, UpdateChanger, UpdateCount, UpdatePrompt, UpdateRefusal, UpdateUndo } from "../api/types";
import { type PlainKey, known, t, tn } from "../lang";

export type UpdateMark = "dot" | "hollow" | "spin" | "ok" | "bad" | "halt";

/** The row of an update card: answered on its card, never as a form over the message box. */
export function isUpdateCard(item: Item): boolean {
  return item.kind === "decision" && !!item.body?.includes('"verb":"update-prompt"');
}

export function counted(u: UpdatePrompt, n: number): string {
  return u.subject === "topic" ? tn(n, "{n} topic", "{n} topics") : tn(n, "{n} task", "{n} tasks");
}

export const changeCount = (changes: UpdateCount[]): number => changes.reduce((n, c) => n + c.count, 0);

/** Some of what the runs changed was undone and some still stands. */
export function partlyUndone(u: UpdatePrompt): boolean {
  if (!u.run || (u.state !== "done" && u.state !== "failed")) return false;
  return u.run.standing < changeCount(u.run.changes);
}

export function folded(u: UpdatePrompt): boolean {
  return u.state === "skipped" || u.state === "undone";
}

export const STATE_WORD: Record<UpdatePrompt["state"], PlainKey> = {
  offered: "offered##update",
  later: "later##update",
  accepted: "accepted##update",
  running: "running##update",
  done: "done##update",
  failed: "failed##update",
  skipped: "skipped##update",
  undone: "undone##update",
};

export function stateLabel(u: UpdatePrompt, now: number): string {
  if (partlyUndone(u)) return t("undone##update");
  if (u.state === "failed") return t("not finished");
  if (u.state !== "running") return t(STATE_WORD[u.state]);
  if (u.waits === "you") return t("waiting for you");
  if (u.waits === "usage") return t("waiting for usage");
  if (u.waits === "network") return t("waiting for the network");
  return u.run ? t("working \u00b7 {n} min", { n: Math.max(0, Math.floor((now - u.run.started) / 60000)) }) : t("working");
}

export function mark(u: UpdatePrompt): UpdateMark {
  if (partlyUndone(u) || folded(u)) return "halt";
  if (u.state === "offered" || (u.state === "running" && u.waits)) return "dot";
  if (u.state === "running") return "spin";
  if (u.state === "done") return "ok";
  return u.state === "failed" ? "bad" : "hollow";
}

export function mayChange(u: UpdatePrompt): string {
  const what = t("{what}, and only these {n}", { what: u.may_change.map(known).join(", "), n: u.found });
  return u.condition ? t("{what}; {condition}", { what, condition: known(u.condition) }) : what;
}

export function waitLine(u: UpdatePrompt, all: UpdatePrompt[]): string {
  if (u.waits === "usage") return t("Starts when there is usage left.");
  if (u.waits === "network") return t("Starts when the network is back.");
  if (u.waits !== "other") return t("Starts in a moment.");
  const running = all.find((x) => x.state === "running");
  return running ? t("Starts when \u201c{title}\u201d is over.", { title: known(running.title) }) : t("Starts after the update accepted before it.");
}

export function settledLine(u: UpdatePrompt): string {
  if (!u.run) return "";
  const line = t("{n} of {what} settled.", { n: u.run.total - u.run.left.length, what: counted(u, u.run.total) });
  return u.waits === "you" ? `${line} ${t("The agent asks you something, below.")}` : line;
}

type Action = { first: (n: number, what: string) => string; more: (n: number) => string };

const CHANGED_WORD: Action = { first: (n, what) => tn(n, "{what} changed", "{what} changed", { what }), more: (n) => tn(n, "{n} changed", "{n} changed") };

const DONE: Record<string, Action> = {
  item_close: { first: (n, what) => tn(n, "{what} closed", "{what} closed", { what }), more: (n) => tn(n, "{n} closed", "{n} closed") },
  item_owner: { first: (n, what) => tn(n, "{what} given to an agent", "{what} given to an agent", { what }), more: (n) => tn(n, "{n} given to an agent", "{n} given to an agent") },
  item_update: CHANGED_WORD,
  item_add: { first: (n, what) => tn(n, "{what} added", "{what} added", { what }), more: (n) => tn(n, "{n} added", "{n} added") },
  item_reopen: { first: (n, what) => tn(n, "{what} reopened", "{what} reopened", { what }), more: (n) => tn(n, "{n} reopened", "{n} reopened") },
  topic_info: { first: (n) => tn(n, "{n} goal written", "{n} goals written"), more: (n) => tn(n, "{n} goal written", "{n} goals written") },
  rename: { first: (n) => tn(n, "{n} renamed", "{n} renamed"), more: (n) => tn(n, "{n} renamed", "{n} renamed") },
  archive: { first: (n) => tn(n, "{n} archived", "{n} archived"), more: (n) => tn(n, "{n} archived", "{n} archived") },
  merge_into: { first: (n) => tn(n, "{n} merged", "{n} merged"), more: (n) => tn(n, "{n} merged", "{n} merged") },
  thread_of: { first: (n) => tn(n, "{n} moved into an area", "{n} moved into an area"), more: (n) => tn(n, "{n} moved into an area", "{n} moved into an area") },
  move_thread: { first: (n) => tn(n, "{n} conversations moved", "{n} conversations moved"), more: (n) => tn(n, "{n} conversations moved", "{n} conversations moved") },
  rename_thread: { first: (n) => tn(n, "{n} conversations renamed", "{n} conversations renamed"), more: (n) => tn(n, "{n} conversations renamed", "{n} conversations renamed") },
  archive_thread: { first: (n) => tn(n, "{n} conversations archived", "{n} conversations archived"), more: (n) => tn(n, "{n} conversations archived", "{n} conversations archived") },
  unarchive_thread: { first: (n) => tn(n, "{n} conversations brought back", "{n} conversations brought back"), more: (n) => tn(n, "{n} conversations brought back", "{n} conversations brought back") },
  move_events: { first: (n) => tn(n, "{n} message moves", "{n} message moves"), more: (n) => tn(n, "{n} message moves", "{n} message moves") },
};

export function doneLine(u: UpdatePrompt): string {
  if (!u.run) return t("Checked by Nier: nothing was left to do.");
  const parts = u.run.changes.map((c, i) => {
    const action = DONE[c.action] ?? CHANGED_WORD;
    return i === 0 && c.action.startsWith("item_") ? action.first(c.count, counted(u, c.count)) : action.more(c.count);
  });
  if (u.run.kept.length) parts.push(tn(u.run.kept.length, "{n} left as it is", "{n} left as they are"));
  const line = t("Checked by Nier: nothing is left to do.");
  if (!parts.length) return line;
  const list = parts.join(", ");
  return `${line} ${u.run.kept.length ? t("{list}:", { list }) : t("{list}.", { list })}`;
}

const BACK: Record<string, (n: number) => string> = {
  item_close: (n) => tn(n, "{n} task opens again", "{n} tasks open again"),
  item_owner: (n) => tn(n, "{n} task returns to you", "{n} tasks return to you"),
  item_update: (n) => tn(n, "{n} task gets its text back", "{n} tasks get their text back"),
  item_add: (n) => tn(n, "{n} added task is withdrawn", "{n} added tasks are withdrawn"),
  item_reopen: (n) => tn(n, "{n} task closes again", "{n} tasks close again"),
  topic_info: (n) => tn(n, "{n} goal is set back", "{n} goals are set back"),
};

export function undoLine(out: UpdateUndo): string {
  const n = out.undone.length;
  const list = out.changes.map((c) => BACK[c.action]?.(c.count) ?? t("{what} are set back", { what: (DONE[c.action] ?? CHANGED_WORD).more(c.count) })).join(", ");
  return tn(n, "{n} change goes back: {list}.", "{n} changes go back: {list}.", { list });
}

const CHANGED: Record<UpdateChanger, PlainKey> = {
  you: "you changed it since",
  agent: "an agent changed it since",
  unknown: "it was changed since",
};

export const stays = (r: UpdateRefusal): string => (r.by ? t(CHANGED[r.by]) : known(r.why));

export const sentence = (text: string): string => (text ? `${text[0].toUpperCase()}${text.slice(1)}` : text);
