import type { Said } from "../api/schema.gen";
import type fr from "./fr";

export type Key = keyof typeof fr;
/** For tables read late: a key with no value to fill, so that `t(TABLE[x])` takes no argument. */
export type PlainKey = Exclude<Key, `${string}{${string}}${string}`>;
/** The languages beside English; `npm run lang -- new <code>` adds its line. */
const OTHERS = {
  fr: { name: "Fran\u00e7ais", lines: () => import("./fr") },
};

export type Lang = "en" | keyof typeof OTHERS;
export type LanguageChoice = "auto" | Lang;
export const LANGS: [Lang, string][] = [["en", "English"], ...Object.entries(OTHERS).map(([code, o]): [Lang, string] => [code as Lang, o.name])];

export type Forms = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string };
export type Lines = Record<string, string | Forms>;
export type Names<S extends string> = S extends `${string}{${infer P}}${infer R}` ? P | Names<R> : never;
export type Tags<S extends string> = S extends `${string}</${infer P}>${infer R}` ? P | Tags<R> : never;
export type Vals<S extends string> = Record<Names<S>, string | number>;
type Args<S extends string, Given extends string = never> = [Exclude<Names<S>, Given>] extends [never] ? [] : [Record<Exclude<Names<S>, Given>, string | number>];

let lang: Lang = "en";
let lines: Lines = {};
let picked: LanguageChoice | null = null;
let plurals = new Intl.PluralRules("en");

export function use(next: Lang, table: Lines = {}, choice: LanguageChoice | null = null) {
  lang = next;
  lines = table;
  picked = choice;
  plurals = new Intl.PluralRules(next);
}

function computerLanguage(): Lang {
  const known = navigator.languages.map((l) => l.split("-")[0]).find((l) => LANGS.some(([code]) => code === l));
  return (known as Lang | undefined) ?? "en";
}

export async function load(choice: LanguageChoice): Promise<Lang> {
  const wanted = choice === "auto" ? computerLanguage() : choice;
  const table = wanted === "en" ? null : await OTHERS[wanted].lines().then((m) => m.default as Lines, () => null);
  use(table ? wanted : "en", table ?? {}, choice);
  return lang;
}

export const language = () => lang;

/** The locale for dates: the computer's own one in the window's language, else as the computer has it, unless the language was chosen by hand. */
export function locale(): string | undefined {
  if (picked === null) return undefined;
  return navigator.languages.find((l) => l.split("-")[0] === lang) ?? (picked === "auto" ? undefined : lang);
}

/** What follows `##` in a key tells two meanings apart and is never shown. */
const english = (key: string) => key.split("##")[0];

export const fill = (text: string, values: Record<string, string | number> = {}) => text.replace(/\{(\w+)\}/g, (all, name: string) => (Object.hasOwn(values, name) ? String(values[name]) : all));

export function line(key: string): string {
  const value = lines[key];
  return typeof value === "string" ? value : english(key);
}

export function t<K extends Key>(key: K, ...args: Args<K>): string {
  return fill(line(key), args[0]);
}

export function tn<K extends Key>(n: number, one: string, other: K, ...rest: Args<K, "n">): string {
  const forms = lines[other];
  const text = typeof forms === "object" ? (forms[plurals.select(n)] ?? forms.other) : english(n === 1 ? one : other);
  return fill(text, { n, ...(rest[0] as Record<string, string | number> | undefined) });
}

/** A fixed sentence written by the server: its French, else itself. Never for words of a person or an agent. */
export function known(text: string): string {
  const value = lines[text];
  return typeof value === "string" ? value : text;
}

const isSaid = (v: unknown): v is Said => typeof v === "object" && v !== null && "key" in v;

function value(v: unknown): string {
  if (isSaid(v)) return told(v);
  return typeof v === "number" && !Number.isInteger(v) ? v.toLocaleString(lang) : String(v);
}

/** A sentence the server wrote with values: its French filled with them, else `text`. */
export function told(said: Said | null | undefined, text: string = said?.text ?? ""): string {
  if (!said) return text;
  const args = said.args ?? {};
  if (Array.isArray(args.list)) return args.list.map(value).join(", ");
  const found = lines[said.key];
  if (found === undefined) return text;
  const form = typeof found === "string" ? found : (found[plurals.select(Number(args.n))] ?? found.other);
  return fill(form, Object.fromEntries(Object.entries(args).map(([k, v]) => [k, value(v)])));
}
