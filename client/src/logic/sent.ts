import type { Dispatch, Topic } from "../api/types";

export type DispatchState = Dispatch["state"];

const ORDER: DispatchState[] = ["waiting", "not_delivered", "working", "finished", "answered", "no_answer"];

export const WORDS: Record<DispatchState, { full: string; short: string }> = {
  waiting: { full: "waiting for you", short: "waiting" },
  not_delivered: { full: "not delivered", short: "not delivered" },
  working: { full: "working", short: "working" },
  finished: { full: "finished", short: "finished" },
  answered: { full: "answered", short: "answered" },
  no_answer: { full: "no answer yet", short: "no answer" },
};

/** What the person has not seen since the latest of it: what waits for them first, then newest first. */
export function unseen(list: Dispatch[]): Dispatch[] {
  return list.filter((d) => !d.seen).sort((a, b) => ORDER.indexOf(a.state) - ORDER.indexOf(b.state) || b.sent_at - a.sent_at);
}

export function totals(list: Dispatch[]): { state: DispatchState; count: number }[] {
  return ORDER.map((state) => ({ state, count: list.filter((d) => d.state === state).length })).filter((t) => t.count > 0);
}

export function sentWhen(ts: number, now: number): string {
  const d = new Date(ts);
  if (d.toDateString() === new Date(now).toDateString()) return d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === new Date(now - 86400000).toDateString()) return "yesterday";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Whether the person had the topic in front of them since `ts`; the conversation that says so does not count. */
export function visitedSince(topic: Topic | undefined, except: number | null, ts: number): boolean {
  return !!topic?.threads.some((t) => t.id !== except && (t.read_at ?? 0) >= ts);
}
