import type { Choice, Item } from "../api/types";
import { t, known, told } from "../lang";

export interface Pick {
  ans: string;
  label: string;
  note: string;
  pending?: boolean;
}

export type Picks = Record<number, Pick>;

const NIER_CHOICES: Item["kind"][] = ["permission", "proposal", "route", "decision"];

export function choiceLabel(item: Item, c: Choice): string {
  if (!c.said) return NIER_CHOICES.includes(item.kind) && c.id !== c.label ? known(c.label) : c.label;
  const text = told(c.said, c.label);
  // The server cuts a long label at 70 characters.
  return c.label.endsWith("...") && [...text].length > 70 ? `${[...text].slice(0, 70).join("")}...` : text;
}

// An agent's own choices are bare strings, so their id is their label: only Nier's are translated.
export function rowChoices(item: Item): { label: string; ans: string }[] {
  if (item.choices && item.choices.length) return item.choices.map((c) => ({ label: choiceLabel(item, c), ans: c.id }));
  if (item.kind === "permission") {
    return [
      { label: t("Allow"), ans: "allow" },
      { label: t("Allow always"), ans: "allow_always" },
      { label: t("Deny"), ans: "deny" },
    ];
  }
  if (item.kind === "proposal") {
    return [
      { label: t("Accept"), ans: "accept" },
      { label: t("Refuse"), ans: "refuse" },
    ];
  }
  if (item.kind === "check" || item.kind === "decision") {
    return [
      { label: t("Yes"), ans: "yes" },
      { label: t("No"), ans: "no" },
    ];
  }
  if (item.kind === "later") return [{ label: t("Done##later"), ans: "done" }];
  return [];
}

/** An answer the server stored and the agent does not have yet. */
export const waitingToSend = (item: Item) => !item.closed && item.blocking && item.state === "selected" && item.kind !== "script";

export const answerText = (item: Item) => item.selected?.note || labelFor(item, item.selected?.choice);

export const pickText = (p: Pick) => p.label + (p.note ? ` (${p.note})` : "");

export const chipText = (item: Item, p: Pick) => `${pickText(p)}: ${item.short || item.text}`;

export function queued(items: Item[], picks: Picks, topic: number): Item[] {
  return items.filter((t) => !t.closed && picks[t.id] && !t.blocking && t.topic_id === topic);
}

export function blockingPicks(items: Item[], picks: Picks, topic: number): Item[] {
  return items.filter((t) => !t.closed && picks[t.id] && t.blocking && t.topic_id === topic);
}

export function sortLater(list: Item[]): Item[] {
  return list.slice().sort((a, b) => Number(a.kind === "later") - Number(b.kind === "later") || a.created - b.created);
}

export interface OutboxSend {
  item: Item;
  pick: Pick;
}

export function planSendQueued(items: Item[], picks: Picks, topic: number): OutboxSend[] {
  return queued(items, picks, topic).map((item) => ({ item, pick: picks[item.id] }));
}

export function planSendBlocking(items: Item[], picks: Picks, topic: number): OutboxSend[] {
  return blockingPicks(items, picks, topic).map((item) => ({ item, pick: picks[item.id] }));
}

export function setPick(picks: Picks, id: number, pick: Pick): Picks {
  return { ...picks, [id]: pick };
}

export function clearPick(picks: Picks, id: number): Picks {
  const next = { ...picks };
  delete next[id];
  return next;
}

export function closedLine(item: Item, pick: Pick): string {
  const label = pick.label.toLowerCase();
  if (item.kind === "permission") return `${label}: ${item.short}`;
  if (item.kind === "question") return t("answered: {answer}", { answer: pick.note || pick.label });
  return `${pick.label}: ${item.short}${pick.note ? ` (${pick.note})` : ""}`;
}

export function labelFor(item: Item, choice: string | null | undefined): string {
  if (!choice) return t("Note");
  return rowChoices(item).find((c) => c.ans === choice)?.label ?? choice;
}

/** A question that came as a form has no choices to offer on its row. */
export function answeredThereOnly(item: Item): boolean {
  return item.kind === "question" && !rowChoices(item).length;
}

export function syncPicks(items: Item[], local: Picks): Picks {
  const next: Picks = {};
  for (const item of items) {
    if (item.closed) continue;
    if (item.state === "selected" && !item.blocking && item.selected) {
      next[item.id] = { ans: item.selected.choice ?? "", label: labelFor(item, item.selected.choice), note: item.selected.note ?? "" };
    } else if (item.blocking && local[item.id] && item.state !== "selected") {
      next[item.id] = local[item.id];
    } else if (!item.blocking && local[item.id] && item.state !== "selected" && local[item.id].pending) {
      next[item.id] = local[item.id];
    }
  }
  return next;
}
