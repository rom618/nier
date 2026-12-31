import type { ClosedItem, Item } from "../api/types";
import { type PlainKey, t, known } from "../lang";

export const forPerson = (i: Item) => i.owner !== "agent";

export const CLOSED_DAYS = 30;

const BY: Record<NonNullable<ClosedItem["by"]>, PlainKey> = { person: "you", agent: "the agent", nier: "Nier" };

export function closerLabel(by: ClosedItem["by"]): string {
  return t(by ? BY[by] : "unknown");
}

export function closedMatches(item: ClosedItem, query: string, topicName = ""): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const hay = `${item.short} ${item.text} ${known(item.line)} ${closerLabel(item.by)} ${topicName}`.toLowerCase();
  return words.every((w) => hay.includes(w));
}
