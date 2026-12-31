import { appendFileSync, readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";

/** `NIER_WALK=1`: the specs run in a pseudo language, and every text on screen that it did not write is noted. */
export const WALK = !!process.env.NIER_WALK;
export const FOUND = join(tmpdir(), `nier-walk-${process.env.E2E_PORT ?? 7341}.jsonl`);

/** Both are dropped by Playwright when it compares text, so the specs read the English. */
const OPEN = "\u200b";
const CLOSE = "\u00ad";

const SRC = join(import.meta.dirname, "../src");

const files = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : [join(dir, e.name)]));

const mark = (text: string) => OPEN + text.split("##")[0].replace(/<\/?\w+>/g, (tag) => CLOSE + tag + OPEN) + CLOSE;

function pseudoFrench(): string {
  const lines: Record<string, unknown> = {};
  for (const file of files(join(SRC, "lang/fr")).filter((f) => f.endsWith(".json"))) for (const key of Object.keys(JSON.parse(readFileSync(file, "utf8")))) lines[key] = mark(key);
  for (const file of files(SRC).filter((f) => /\.tsx?$/.test(f) && !f.includes(".test."))) {
    for (const m of readFileSync(file, "utf8").matchAll(/\b(?:tn|trn)\([^"]*("(?:[^"\\]|\\.)*"),\s*("(?:[^"\\]|\\.)*")/g)) {
      const [one, other] = [JSON.parse(m[1]) as string, JSON.parse(m[2]) as string];
      lines[other] = { one: mark(one), other: mark(other) };
    }
  }
  return `export default ${JSON.stringify(lines)};`;
}

/** Names, keys and units, the same in every language. */
const SAME = ["Nier", "Claude Code", "Claude", "Codex", "OpenAI", "Gemini", "Antigravity", "pi", "Opus", "Sonnet", "Haiku", "Fable", "English", "Fran\u00e7ais", "Ctrl", "Alt", "Tab", "accept edits", "k", "M", "G", "px"];

function watch({ same, open, close }: { same: string[]; open: string; close: string }) {
  const known = new Set<string>();
  const seen = new Set<string>();
  let all = "";
  const flat = (s: string) => s.replace(/\s+/g, " ").trim();
  const learn = (value: unknown): void => {
    if (typeof value === "string") {
      const text = flat(value);
      if (text && !known.has(text)) {
        known.add(text);
        all += `\u0001${text}`;
      }
    } else if (value && typeof value === "object") Object.values(value).forEach(learn);
  };
  const parse = JSON.parse;
  JSON.parse = (text, reviver) => {
    const value = parse(text, reviver);
    learn(value);
    return value;
  };
  for (const read of ["json", "text"] as const) {
    const own = Response.prototype[read] as (this: Response) => Promise<unknown>;
    Response.prototype[read] = async function (this: Response) {
      const value = await own.call(this);
      learn(value);
      return value as never;
    };
  }

  addEventListener("input", (event) => learn((event.target as HTMLInputElement).value), true);
  const stored = Storage.prototype.getItem;
  Storage.prototype.getItem = function (key) {
    const value = stored.call(this, key);
    learn(value);
    return value;
  };

  // French is loaded, but dates, numbers and plurals stay the English ones the specs compare.
  Object.defineProperty(navigator, "languages", { get: () => ["fr-FR"] });
  const english = (locale: unknown) => (typeof locale === "string" && locale.startsWith("fr") ? "en-US" : (locale as string | undefined));
  const Rules = Intl.PluralRules;
  (Intl as { PluralRules: unknown }).PluralRules = class extends Rules {
    constructor(locale?: Intl.LocalesArgument, options?: Intl.PluralRulesOptions) {
      super(english(locale), options);
    }
  };
  for (const [proto, name] of [[Date.prototype, "toLocaleDateString"], [Date.prototype, "toLocaleTimeString"], [Date.prototype, "toLocaleString"], [Number.prototype, "toLocaleString"]] as const) {
    const methods = proto as unknown as Record<string, (locale?: unknown, options?: unknown) => string>;
    const own = methods[name];
    methods[name] = function (this: unknown, locale?: unknown, options?: unknown) {
      const out = own.call(this, english(locale), options);
      learn(out);
      return out;
    };
  }

  const short = [...same].sort((a, b) => b.length - a.length);
  const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const without = (text: string, word: string) => text.replace(new RegExp(`(?<!\\p{L})${escape(word)}(?!\\p{L})`, "gu"), " ");
  const marked = new RegExp(`${open}[^${open}${close}]*${close}`, "g");
  const bare = (text: string) => {
    let rest = text;
    for (let before = ""; before !== rest; ) {
      before = rest;
      rest = rest.replace(marked, "\u0002");
    }
    return rest.split("\u0002").map(flat).filter((part) => {
      const whole = part.replace(/(\.\.\.|\u2026)$/, "").trim();
      // A short word found inside a sentence of the server proves nothing: it has to be a whole value of it.
      if (!/\p{L}{2}/u.test(part) || /[\x00-\x08\ufffd]/.test(part) || known.has(whole) || ((whole.length >= 12 || /^\S*\w[./_(]\w?\S*$/.test(whole)) && all.includes(whole))) return false;
      let left = part;
      for (const word of short) left = without(left, word);
      for (const word of known) if (word.length > 2 && left.includes(word)) left = without(left, word);
      return /\p{L}{2}/u.test(left);
    });
  };

  const pending: { where: string; text: string }[] = [];
  const note = (where: string, text: string | null) => {
    if (!text || seen.has(where + text)) return;
    seen.add(where + text);
    for (const part of bare(text)) pending.push({ where, text: part.replace(/\d+/g, "#") });
  };
  const ATTRIBUTES = ["title", "aria-label", "placeholder", "alt"];
  const look = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const parent = node.parentElement;
      if (parent && !parent.closest("style, script")) note(`text ${parent.tagName.toLowerCase()}`, node.textContent);
    } else if (node instanceof Element) {
      for (const name of ATTRIBUTES) note(`${name} ${node.tagName.toLowerCase()}`, node.getAttribute(name));
      node.childNodes.forEach(look);
    }
  };
  new MutationObserver((changes) => {
    for (const change of changes) {
      if (change.type === "childList") change.addedNodes.forEach(look);
      else if (change.type === "characterData") look(change.target);
      else note(`${change.attributeName} ${(change.target as Element).tagName.toLowerCase()}`, (change.target as Element).getAttribute(change.attributeName!));
    }
    if (pending.length) void (window as unknown as { nierWalk: (found: unknown) => void }).nierWalk(pending.splice(0));
  }).observe(document, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ATTRIBUTES });
}

const walking = new WeakSet<Page>();

export async function walk(page: Page) {
  if (walking.has(page)) return;
  walking.add(page);
  const french = pseudoFrench();
  const note = (found: object) => appendFileSync(FOUND, `${JSON.stringify(found)}\n`);
  note({ where: "walked", text: "" });
  await page.route("**/assets/fr-*.js", (route) => route.fulfill({ contentType: "text/javascript", body: french }));
  await page.exposeFunction("nierWalk", (found: { where: string; text: string }[]) => found.forEach(note));
  page.on("request", (request) => {
    const body = request.postData();
    if (body && (body.includes(OPEN) || body.includes("\\u200b"))) note({ where: "sent to the server", text: `${request.method()} ${new URL(request.url()).pathname}` });
  });
  await page.addInitScript(watch, { same: SAME, open: OPEN, close: CLOSE });
}
