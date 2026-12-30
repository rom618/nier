import type { OptionIn, OptionView } from "../api/types";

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
  if (o.unavailable) return { tag: "not here", why: o.unavailable };
  if (o.set_by) return { tag: "set by configuration", why: `Set by the configuration (${o.set_by})` };
  if (o.id === NOTIFICATIONS) return app.desktop ? null : { tag: "desktop app only", why: "Choose it in the desktop app" };
  return null;
}

export const firstForm = (options: OptionView[]) => options.every((o) => !o.shown);

export const hasUnseen = (options: OptionView[]) => options.some((o) => !o.shown);

export function optionRows(options: OptionView[], app: AppFacts): OptionRow[] {
  const first = firstForm(options);
  return options.map((o) => {
    const current = o.id === NOTIFICATIONS && app.desktop ? app.notify : o.ticked === true;
    return { id: o.id, group: o.group, name: o.name, description: o.description, isNew: !first && !o.shown, shown: o.shown, current, initial: o.default, locked: lockOf(o, app) };
  });
}

/** A form with a single box to tick is not worth opening by itself. */
export const worthAsking = (rows: OptionRow[]) => rows.filter((r) => !r.locked).length >= 2;

export function sections(rows: OptionRow[]): { title: string; rows: OptionRow[] }[] {
  const out: { title: string; rows: OptionRow[] }[] = [];
  for (const row of [...rows.filter((r) => r.isNew), ...rows.filter((r) => !r.isNew)]) {
    const title = row.isNew ? "New" : row.group;
    const last = out[out.length - 1];
    if (last?.title === title) last.rows.push(row);
    else out.push({ title, rows: [row] });
  }
  return out;
}

export function formTitle(rows: OptionRow[]): string {
  if (rows.every((r) => !r.shown)) return "Choose your options";
  return rows.some((r) => r.isNew) ? "New options" : "Options";
}

export const tickOf = (row: OptionRow, ticks: Ticks) => ticks[row.id] ?? row.current;

export function setEvery(rows: OptionRow[], value: (row: OptionRow) => boolean): Ticks {
  // Coding rules are proposed: "All" never chooses them.
  return Object.fromEntries(rows.filter((r) => !r.locked && !(isCoding(r.id) && value(r))).map((r) => [r.id, value(r)]));
}

/** `edited`: rows that stay ticked but whose own list changed. */
export function changeLine(rows: OptionRow[], ticks: Ticks, edited: string[] = []): string {
  const named = (on: boolean) => rows.filter((r) => tickOf(r, ticks) === on && r.current !== on).map((r) => r.name);
  const parts = [["Adds", named(true)], ["Removes", named(false)], ["Changes", rows.filter((r) => edited.includes(r.id)).map((r) => r.name)]] as const;
  return parts.filter(([, names]) => names.length).map(([verb, names]) => `${verb}: ${names.join(", ")}.`).join(" ") || "Nothing changes.";
}

export function applyLabel(rows: OptionRow[], ticks: Ticks, edited: string[] = []): string {
  const n = rows.filter((r) => tickOf(r, ticks) !== r.current).length + edited.length;
  return n ? `Save ${n} ${n === 1 ? "change" : "changes"}` : "Done";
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
