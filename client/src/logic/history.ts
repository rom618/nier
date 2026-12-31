import type { ConversationEvent, HistoryEntry } from "../api/types";
import { ageStr, minutesSince, monthDay } from "./format";
import { t, tn } from "../lang";

export const HISTORY_PAGE = 200;

export function rangeLabel(e: Pick<HistoryEntry, "started" | "ended">): string {
  const a = monthDay(e.started);
  if (!e.ended) return a;
  const b = monthDay(e.ended);
  return a === b ? a : t("{a} to {b}", { a, b });
}

export function entryTitle(e: Pick<HistoryEntry, "title" | "session_id">): string {
  const title = (e.title ?? "").trim();
  return title || t("Session {id}", { id: e.session_id.slice(0, 8) });
}

export function msgCount(n: number): string {
  return tn(n, "{n} message", "{n} messages");
}

export function lastId(events: { id: number }[]): number | undefined {
  return events.length ? events[events.length - 1].id : undefined;
}

export function mergePage(have: ConversationEvent[], page: ConversationEvent[]): ConversationEvent[] {
  const seen = new Set(have.map((e) => e.id));
  return have.concat(page.filter((e) => !seen.has(e.id)));
}

export function pagePath(transcript: number, after: number | undefined, limit = HISTORY_PAGE): string {
  const q = new URLSearchParams({ limit: String(limit) });
  if (after !== undefined) q.set("after", String(after));
  return `/api/transcripts/${transcript}/events?${q}`;
}

export function importNotice(e: Pick<HistoryEntry, "import_state" | "last_change">, now: number): string | null {
  if (e.import_state === "merged") return t("Its messages are shown under the session that continued it.");
  if (e.import_state !== "settling" && e.import_state !== "queued") return null;
  const when = e.last_change ? ` ${t("Last changed {time} ago.", { time: ageStr(minutesSince(e.last_change, now)) })}` : "";
  if (e.import_state === "settling") return t("Running in a terminal, shown here once it has been quiet for 10 minutes.") + when;
  return t("Not imported yet: it is read on the next scan, every 10 minutes.") + when;
}
