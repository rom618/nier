import type { OptionIn, OptionView } from "../api/types";
import { type Key, t, tn, known, told } from "../lang";

/** What this app knows and the server does not. */
export interface AppFacts {
  desktop: boolean;
  notify: boolean;
}

export interface OptionRow {
  id: string;
  group: string;
  name: string;
  description: string;
  isNew: boolean;
  shown: boolean;
  current: boolean;
  initial: boolean;
  locked: { tag: string; why: string } | null;
}

export type Ticks = Record<string, boolean>;

export const NOTIFICATIONS = "notifications";
export const CODING = "coding";
/** "coding", or one coding rule asked about on its own. */
const isCoding = (id: string) => id === CODING || id.startsWith(`${CODING}-`);

function lockOf(o: OptionView, app: AppFacts): OptionRow["locked"] {
  if (o.unavailable) return { tag: t("not here"), why: told(o.unavailable_said, known(o.unavailable)) };
  if (o.set_by) return { tag: t("set by configuration"), why: t("Set by the configuration ({who})", { who: o.set_by }) };
  if (o.id === NOTIFICATIONS) return app.desktop ? null : { tag: t("desktop app only"), why: t("Choose it in the desktop app") };
  return null;
}

export const firstForm = (options: OptionView[]) => options.every((o) => !o.shown);

export const hasUnseen = (options: OptionView[]) => options.some((o) => !o.shown);

/** The server joins what an option does and when a change applies. */
function described(text: string): string {
  const at = text.lastIndexOf("; ");
  return known(text) !== text || at < 0 ? known(text) : t("{what}; {when}", { what: known(text.slice(0, at)), when: known(text.slice(at + 2)) });
}

export function optionRows(options: OptionView[], app: AppFacts): OptionRow[] {
  const first = firstForm(options);
  return options.map((o) => {
    const current = o.id === NOTIFICATIONS && app.desktop ? app.notify : o.ticked === true;
    return { id: o.id, group: known(o.group), name: known(o.name), description: described(o.description), isNew: !first && !o.shown, shown: o.shown, current, initial: o.default, locked: lockOf(o, app) };
  });
}

/** A form with a single box to tick is not worth opening by itself. */
export const worthAsking = (rows: OptionRow[]) => rows.filter((r) => !r.locked).length >= 2;

export function sections(rows: OptionRow[]): { title: string; rows: OptionRow[] }[] {
  const out: { title: string; rows: OptionRow[] }[] = [];
  for (const row of [...rows.filter((r) => r.isNew), ...rows.filter((r) => !r.isNew)]) {
    const title = row.isNew ? t("New##section") : row.group;
    const last = out[out.length - 1];
    if (last?.title === title) last.rows.push(row);
    else out.push({ title, rows: [row] });
  }
  return out;
}

export function formTitle(rows: OptionRow[]): string {
  if (rows.every((r) => !r.shown)) return t("Choose your options");
  return rows.some((r) => r.isNew) ? t("New options") : t("Options");
}

export const tickOf = (row: OptionRow, ticks: Ticks) => ticks[row.id] ?? row.current;

export function setEvery(rows: OptionRow[], value: (row: OptionRow) => boolean): Ticks {
  // Coding rules are proposed: "All" never chooses them.
  return Object.fromEntries(rows.filter((r) => !r.locked && !(isCoding(r.id) && value(r))).map((r) => [r.id, value(r)]));
}

/** `edited`: rows that stay ticked but whose own list changed. */
export function changeLine(rows: OptionRow[], ticks: Ticks, edited: string[] = []): string {
  const named = (on: boolean) => rows.filter((r) => tickOf(r, ticks) === on && r.current !== on).map((r) => r.name);
  const parts: [Key, string[]][] = [["Adds: {names}.", named(true)], ["Removes: {names}.", named(false)], ["Changes: {names}.", rows.filter((r) => edited.includes(r.id)).map((r) => r.name)]];
  return parts.filter(([, names]) => names.length).map(([line, names]) => t(line as "Adds: {names}.", { names: names.join(", ") })).join(" ") || t("Nothing changes.");
}

export function applyLabel(rows: OptionRow[], ticks: Ticks, edited: string[] = []): string {
  const n = rows.filter((r) => tickOf(r, ticks) !== r.current).length + edited.length;
  return n ? tn(n, "Save {n} change", "Save {n} changes") : t("Done##button");
}

/** Leaving changes no option, but what was on screen is not offered again. */
export const seenOf = (rows: OptionRow[]): { id: string; body: OptionIn }[] => rows.filter((r) => !r.shown).map((r) => ({ id: r.id, body: {} }));

/** An option that cannot be switched is only marked as seen, so it keeps following the computer. */
export function savesOf(rows: OptionRow[], ticks: Ticks): { id: string; body: OptionIn }[] {
  return rows.flatMap((r) => {
    const ticked = tickOf(r, ticks);
    if (r.shown && (r.locked || ticked === r.current)) return [];
    return [{ id: r.id, body: r.locked ? {} : { ticked } }];
  });
}
