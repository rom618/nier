import type { RepoView, ToldRule } from "../api/types";
import { t, type PlainKey, language, locale, tn, known } from "../lang";
import { num } from "./format";

export const COLUMNS = [
  { key: "on", label: "On##column" },
  { key: "order", label: "Order##column" },
  { key: "title", label: "Rule##column" },
  { key: "from", label: "From##column" },
  { key: "size", label: "Size##column" },
  { key: "state", label: "State##column" },
] as const satisfies readonly { key: string; label: PlainKey }[];

export type Column = (typeof COLUMNS)[number]["key"];

export interface Sort {
  column: Column;
  desc: boolean;
}

/** The values kept, per column; a column that is not here keeps everything. */
export type Filters = Partial<Record<Column, string[]>>;

export const sizeText = (bytes: number) => t("{n} KB", { n: bytes < 52 ? `<${num(0.1, 1)}` : num(bytes / 1024, 1) });

/** A file an engine reads by itself has no size to show: Nier does not send it. */
export const ruleSize = (r: ToldRule) => (r.kind === "outside" ? "" : sizeText(r.bytes));

/** A rule without a rank comes after every ranked one. */
export const orderText = (r: ToldRule) => (r.order ? String(r.order) : "-");

export const changedToday = (at: number | null | undefined, now = new Date()) => !!at && new Date(at).toDateString() === now.toDateString();

export function whenText(at: number, now = new Date()): string {
  const date = new Date(at);
  const where = language() === "en" ? "en-GB" : locale();
  const time = date.toLocaleTimeString(where, { hour: "2-digit", minute: "2-digit" });
  return date.toDateString() === now.toDateString() ? t("today {time}", { time }) : t("{date} {time}##when", { date: date.toLocaleDateString(where, { day: "numeric", month: "short" }), time });
}

export function repoLine(repo: RepoView, rules: ToldRule[], now = new Date()): string {
  const changed = rules.filter((r) => changedToday(r.changed_at, now)).length;
  // Before a first read, only the configuration says whose repository it is.
  const parts = [repo.company ? t("From your company") : repo.set_by_config && !repo.read_at ? t("The company's repository") : t("Your repository")];
  parts.push(repo.read_at ? t("read {when}", { when: whenText(repo.read_at, now) }) : t("not read yet"));
  if (changed) parts.push(tn(changed, "{n} rule changed", "{n} rules changed"));
  if (repo.set_by_config) parts.push(t("set by configuration"));
  return parts.join(", ");
}

export const replacedEverywhere = (r: ToldRule) => !!r.replaced_by && !r.engines.length;

/** A state shown as a tag rather than as plain words. */
export const tagged = (r: ToldRule) => !!(r.unavailable || r.new_text || r.replaced_by || r.engines.length || changedToday(r.changed_at) || r.company || r.given);

export const fromText = (r: ToldRule): string => (r.kind === "topic" ? t("Topic {name}", { name: r.from.slice(r.from.indexOf(" ") + 1) }) : known(r.from));

export function stateText(r: ToldRule): string {
  if (r.unavailable) return known(r.unavailable.tag);
  if (r.replaced_by) return r.engines.length ? t("{rule} wins on {engines}", { rule: r.replaced_by, engines: r.engines.join(", ") }) : t("{rule} wins", { rule: r.replaced_by });
  if (r.new_text) return t("new wording");
  if (changedToday(r.changed_at)) return t("changed today");
  if (r.engines.length) return t("{engines} only", { engines: r.engines.join(", ") });
  if (r.company) return t("from your company");
  if (r.given) return t("given by your organisation");
  return !r.always && !r.on ? t("off##rule") : "";
}

export function cellText(r: ToldRule, column: Column): string {
  switch (column) {
    case "on":
      return r.kind === "outside" ? "" : r.always ? t("always##rule") : r.on ? t("on##rule") : t("off##rule");
    case "order":
      return orderText(r);
    case "title":
      return r.title;
    case "from":
      return fromText(r);
    case "size":
      return ruleSize(r);
    case "state":
      return stateText(r);
  }
}

function compare(a: ToldRule, b: ToldRule, column: Column): number {
  if (column === "size") return a.bytes - b.bytes;
  if (column === "order") return (a.order || Infinity) - (b.order || Infinity) || 0;
  return cellText(a, column).localeCompare(cellText(b, column));
}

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
