import type { ToldRule } from "../api/types";

export const COLUMNS = [
  { key: "on", label: "On" },
  { key: "order", label: "Order" },
  { key: "title", label: "Rule" },
  { key: "from", label: "From" },
  { key: "size", label: "Size" },
  { key: "state", label: "State" },
] as const;

export type Column = (typeof COLUMNS)[number]["key"];

export interface Sort {
  column: Column;
  desc: boolean;
}

/** The values kept, per column; a column that is not here keeps everything. */
export type Filters = Partial<Record<Column, string[]>>;

export const sizeText = (bytes: number) => (bytes < 52 ? "<0.1 KB" : `${(bytes / 1024).toFixed(1)} KB`);

export function stateText(r: ToldRule): string {
  if (r.unavailable) return r.unavailable.tag;
  if (r.new_text) return "new wording";
  return !r.always && !r.on ? "off" : "";
}

export function cellText(r: ToldRule, column: Column): string {
  switch (column) {
    case "on":
      return r.always ? "always" : r.on ? "on" : "off";
    case "order":
      return String(r.order);
    case "title":
      return r.title;
    case "from":
      return r.from;
    case "size":
      return sizeText(r.bytes);
    case "state":
      return stateText(r);
  }
}

const compare = (a: ToldRule, b: ToldRule, column: Column) =>
  column === "size" ? a.bytes - b.bytes : cellText(a, column).localeCompare(cellText(b, column));

/** The choices a column's filter offers. */
export function choicesOf(rules: ToldRule[], column: Column): string[] {
  const first = new Map<string, ToldRule>();
  for (const r of rules) if (!first.has(cellText(r, column))) first.set(cellText(r, column), r);
  return [...first.values()].sort((a, b) => compare(a, b, column)).map((r) => cellText(r, column));
}

/** Rows that pass every filter, sorted; equal rows keep the server's order. */
export function shownRules(rules: ToldRule[], filters: Filters, sort: Sort): ToldRule[] {
  const kept = rules.filter((r) => COLUMNS.every(({ key }) => !filters[key] || filters[key].includes(cellText(r, key))));
  return kept.sort((a, b) => (sort.desc ? -compare(a, b, sort.column) : compare(a, b, sort.column)));
}

export function toggleChoice(filters: Filters, column: Column, value: string, choices: string[]): Filters {
  const current = filters[column] ?? choices;
  const next = current.includes(value) ? current.filter((v) => v !== value) : [...current, value];
  const rest = { ...filters };
  delete rest[column];
  return choices.every((c) => next.includes(c)) ? rest : { ...rest, [column]: next };
}

export const nextSort = (sort: Sort, column: Column): Sort => ({ column, desc: sort.column === column && !sort.desc });

export const codingOf = (rules: ToldRule[]) => rules.filter((r) => r.kind === "coding");

/** What the coding list opens with: the rules in use, else the proposed ones. */
export function startPicks(coding: ToldRule[]): string[] {
  const used = coding.filter((r) => r.on);
  return (used.length ? used : coding.filter((r) => r.tick && !r.unavailable)).map((r) => r.id);
}

/** A rule goes with the ones it depends on, and leaves with the ones that depend on it. */
export function togglePick(coding: ToldRule[], picks: string[], id: string): string[] {
  if (picks.includes(id)) {
    const gone = new Set([id, ...coding.filter((r) => r.depends.includes(id)).map((r) => r.id)]);
    return picks.filter((p) => !gone.has(p));
  }
  return [...new Set([...picks, ...(coding.find((r) => r.id === id)?.depends ?? []), id])];
}
