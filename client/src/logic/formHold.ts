import type { Item } from "../api/types";

export const FORM_TYPING_QUIET_MS = 10000;

export type FormHeld = Record<number, number>;

export const isForm = (i: Item): boolean => !i.closed && i.blocking && (i.kind === "permission" || i.kind === "question");

export function typingActive(lastKeyAt: number | null | undefined, now: number): boolean {
  return lastKeyAt != null && now - lastKeyAt < FORM_TYPING_QUIET_MS;
}

export function holdsOnArrival(item: Item, lastKeyAt: number | null | undefined, now: number): boolean {
  return isForm(item) && typingActive(lastKeyAt, now);
}

/** The holds once the items went from `before` to `after`: each form that is new and finds its thread typed in is held. */
export function holdArrivals(before: Item[], after: Item[], typedAt: Record<number, number>, held: FormHeld, now: number): FormHeld {
  const known = new Set(before.filter(isForm).map((i) => i.id));
  const arrived = after.filter((i) => !known.has(i.id) && holdsOnArrival(i, typedAt[i.thread_id], now));
  return arrived.length ? { ...held, ...Object.fromEntries(arrived.map((i) => [i.id, i.thread_id])) } : held;
}

export function visibleForms(items: Item[], thread: number | null, lastKeyAt: number | null | undefined, held: FormHeld, now: number): Item[] {
  if (thread === null || !typingActive(lastKeyAt, now)) return items;
  return items.filter((i) => !(i.thread_id === thread && held[i.id] !== undefined));
}

export function withoutHeld(items: Item[], held: FormHeld): Item[] {
  return items.filter((i) => held[i.id] === undefined);
}

export function released(held: FormHeld, typedAt: Record<number, number>, now: number): number[] {
  return Object.keys(held)
    .map(Number)
    .filter((id) => !typingActive(typedAt[held[id]], now));
}
