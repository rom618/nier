import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { parseSync } from "vite";
import { describe, expect, it } from "vitest";
import { check } from "../../dev/lang";

const SRC = join(__dirname, "..");
const RUST = join(SRC, "../../crates/nier/src");
const AREAS = ["conversation", "settings", "figures", "screens"];

/** Product names and permission modes, the same in every language. */
const NAMES = new Set(["Nier", "Claude", "Claude Code", "Codex", "Gemini", "Antigravity", "accept edits", "svg", "https://", "tailscale serve --bg 7342", "systemctl --user restart nier", "nier service restart nier", "repo/topics/name.md", "&uarr;", "&darr;", "&times;"]);
/** Declarations whose strings stay English: sent to agents, or a format of the English window alone. */
const ENGLISH: Record<string, string[]> = {
  "components/TaskList.tsx": ["REVIEW_PROMPT"],
  "logic/promptForm.ts": ["CHAT_TEXT"],
  "logic/events.ts": ["INTERRUPTED_START", "INTERRUPTED_BEFORE_READ", "UNSENT_RETRYING", "HEADER_START", "answerLines"],
  "logic/route.ts": ["useInsteadNote"],
  "api/adapt.ts": ["MAIN_ARG_KEYS"],
  "logic/reader.ts": ["askDraft"],
  "api/stream.ts": ["run"],
  "components/slotWidths.ts": ["font"],
  "logic/roadmap.ts": ["DAYS", "MONTHS"],
};

const TEXT_ATTR = new Set(["title", "aria-label", "placeholder", "alt", "hint", "label", "text", "aria-description", "aria-valuetext", "sub", "empty", "note", "detail", "head", "name"]);
const DEAD_ATTR = /^(className|menuClass|id|key|type|role|href|src|d|viewBox|style|rel|target|data-.*|aria-(?!label|desc|valuetext).*|icon|size|kind|fill|stroke.*|tabIndex|inputMode|enterKeyHint|autoC.*|spellCheck|points|transform|view|mode|k|to)$/;
const DEAD_CALL = /^(querySelector|querySelectorAll|closest|matches|getElementById|setProperty|addEventListener|getItem|invoke|matchMedia|execCommand)$/;
const CSS = /\b(clamp|minmax|calc|var)\(/;
const LETTERS = /\p{L}/u;

function looks(s: string): boolean {
  const t = s.trim();
  if (!LETTERS.test(t) || CSS.test(t)) return false;
  if (/^[a-z0-9_.:/#@%()[\]=>*+~,-]+$/.test(t)) return false;
  if (/^\s*[.#[]/.test(s) && !/[A-Z]/.test(s)) return false;
  return /\p{L}[\p{L}'’.,:;!?…)]* +[\p{L}(0-9]/u.test(t) || /^[A-Z][a-z]+[.…!?:]*$/.test(t);
}

type Node = { type: string; [field: string]: any };
type Context = { kind?: string; skip?: boolean; keys?: boolean; inFunction?: boolean; jsx?: boolean };

function typedAsKey(node: unknown): boolean {
  if (!node || typeof node !== "object") return false;
  const n = node as Node;
  if (n.type === "TSTypeReference" && /^(Key|PlainKey)$/.test(n.typeName?.name)) return true;
  return Object.values(n).some(typedAsKey);
}

function scan(rel: string, code: string) {
  const texts = new Set<string>();
  const literals = new Set<string>();
  const atLoad: string[] = [];
  const english = ENGLISH[rel] ?? [];

  const own = new Map<string, "t" | "tn">();
  const collect = (node: unknown) => {
    if (!node || typeof node !== "object") return;
    const n = node as Node;
    if (n.type === "Literal" && typeof n.value === "string") literals.add(n.value);
    if (n.type === "TemplateLiteral" && n.expressions.length === 0) literals.add(n.quasis[0].value.cooked);
    for (const child of Object.values(n)) collect(child);
  };

  const visit = (node: unknown, ctx: Context): void => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach((x) => visit(x, ctx));
    const n = node as Node;
    if (!n.type) return;
    if (/^TS/.test(n.type) && !/TSAs|TSNonNull|TSSatisfies/.test(n.type)) return;
    const add = (text: string) => {
      const clean = text.replace(/\s+/g, " ").trim();
      if (!ctx.keys && !NAMES.has(clean)) texts.add(clean);
    };
    const children = (context: Context) => {
      for (const [field, child] of Object.entries(n)) if (!["type", "start", "end", "key"].includes(field)) visit(child, context);
    };
    switch (n.type) {
      case "ImportDeclaration":
        if (/(^|\/)lang$/.test(n.source.value)) for (const s of n.specifiers) if (s.imported?.name === "t" || s.imported?.name === "tn") own.set(s.local.name, s.imported.name);
        return;
      case "ExportAllDeclaration":
      case "ImportExpression":
        return;
      case "JSXText":
        if (LETTERS.test(n.value)) add(n.value);
        return;
      case "JSXAttribute": {
        const name: string = typeof n.name.name === "string" ? n.name.name : n.name.name.name;
        const value = n.value;
        if (!value) return;
        if (DEAD_ATTR.test(name)) return visit(value, { ...ctx, skip: true });
        if (value.type === "Literal") {
          if (TEXT_ATTR.has(name) ? LETTERS.test(value.value) : looks(value.value)) add(value.value);
          return;
        }
        return visit(value, { ...ctx, kind: TEXT_ATTR.has(name) ? "attr" : "expr", skip: false, jsx: true });
      }
      case "JSXExpressionContainer":
        return visit(n.expression, { ...ctx, kind: ctx.kind === "attr" ? "attr" : "node", jsx: true });
      case "JSXElement":
        if (n.openingElement.name.name === "T" && !ctx.inFunction) atLoad.push("<T>");
        visit(n.openingElement, { ...ctx, kind: undefined });
        return visit(n.children, { ...ctx, kind: undefined, skip: false });
      case "ArrowFunctionExpression":
      case "FunctionExpression":
      case "FunctionDeclaration": {
        if (english.includes(n.id?.name)) return;
        const inside = { ...ctx, kind: undefined, skip: false, jsx: false, inFunction: true, keys: ctx.keys || typedAsKey(n.returnType) };
        visit(n.params, inside);
        return visit(n.body, inside);
      }
      case "VariableDeclarator":
        if (english.includes(n.id.name)) return;
        visit(n.id, ctx);
        return visit(n.init, { ...ctx, keys: ctx.keys || typedAsKey(n.id.typeAnnotation) });
      case "TSSatisfiesExpression":
      case "TSAsExpression":
        return visit(n.expression, { ...ctx, keys: ctx.keys || typedAsKey(n.typeAnnotation) });
      case "BinaryExpression":
        if (/^[!=]==?$/.test(n.operator)) return [n.left, n.right].forEach((side) => side.type !== "Literal" && visit(side, ctx));
        break;
      case "SwitchCase":
        return visit(n.consequent, ctx);
      case "CallExpression": {
        const callee = n.callee;
        const name: string = callee.type === "Identifier" ? callee.name : (callee.property?.name ?? "");
        const said = callee.type === "Identifier" ? own.get(name) : undefined;
        if (said) {
          if (!ctx.inFunction) atLoad.push(`${said}()`);
          return n.arguments.slice(said === "t" ? 1 : 3).forEach((a: Node) => visit(a, ctx));
        }
        if (callee.object?.name === "console" || DEAD_CALL.test(name)) return;
        if (/^(startsWith|endsWith|includes|indexOf|split|test|match|replace|replaceAll)$/.test(name)) {
          visit(callee.object, ctx);
          return n.arguments.forEach((a: Node) => a.type !== "Literal" && visit(a, ctx));
        }
        const kind = /^(toast|fail|notice|localEvent|flash|confirm)$/.test(name) ? "toast" : ctx.kind;
        visit(callee, ctx);
        return visit(n.arguments, { ...ctx, kind, skip: kind === "toast" ? false : ctx.skip });
      }
      case "NewExpression":
        if (n.callee.name === "RegExp") return;
        if (n.callee.name === "Error") return visit(n.arguments, { ...ctx, kind: "error", skip: false });
        break;
      case "Property":
        if (n.computed) visit(n.key, ctx);
        return visit(n.value, ctx);
      case "MemberExpression":
        return visit(n.object, ctx);
      case "TemplateLiteral": {
        if (!ctx.skip) {
          const text = n.quasis.map((q: Node, i: number) => q.value.cooked + (i < n.expressions.length ? "{}" : "")).join("");
          const bare = n.quasis.map((q: Node) => q.value.cooked).join(" ");
          const sentence = looks(text.replace(/\{\}/g, "X1")) && LETTERS.test(bare) && (/ /.test(bare.trim()) || / \p{L}|\p{L} /u.test(bare));
          const labelled = ctx.kind !== undefined && LETTERS.test(bare) && /\d|\{\}/.test(text) && !/[-/_#=.]/.test(bare);
          if (!CSS.test(text) && (sentence || labelled)) add(text);
        }
        return visit(n.expressions, ctx);
      }
      case "Literal":
        if (typeof n.value === "string" && !ctx.skip && looks(n.value)) add(n.value);
        return;
    }
    children(ctx);
  };

  const { program, errors } = parseSync(rel, code);
  if (errors.length) throw new Error(`${rel}: ${errors[0].message}`);
  collect(program);
  visit(program.body, {});
  return { texts, literals, atLoad };
}

function walk(dir: string, suffix: RegExp): string[] {
  return readdirSync(dir)
    .sort()
    .flatMap((name) => {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) return walk(path, suffix);
      return suffix.test(name) && !/\.test\.tsx?$/.test(name) && !name.endsWith(".gen.ts") ? [path] : [];
    });
}

const read = (path: string) => readFileSync(path, "utf8");
const rel = (path: string) => relative(SRC, path).replaceAll("\\", "/");
const sources = walk(SRC, /\.tsx?$/)
  .filter((path) => !rel(path).startsWith("lang/"))
  .map((path) => ({ file: rel(path), ...scan(rel(path), read(path)) }));

const lists: { area: string; file: string; texts: string[] }[] = AREAS.flatMap((area) =>
  Object.entries(JSON.parse(read(join(__dirname, "allowed", `${area}.json`))) as Record<string, string[]>).map(([file, texts]) => ({ area, file, texts })),
);

const catalogue = walk(join(__dirname, "fr"), /\.json$/).map((path) => ({ file: rel(path), raw: read(path), lines: JSON.parse(read(path)) as Record<string, string | Record<string, string>> }));
const keys = catalogue.flatMap((c) => Object.keys(c.lines));

const UPDATES = join(RUST, "../prompts/updates");
const onCards = existsSync(UPDATES) ? walk(UPDATES, /\.md$/).flatMap((path) => [...read(path).split(/^---$/m)[1].matchAll(/^(?:title|why|never_touches|condition|may_change): \[?(.+?)\]?$/gm)].flatMap((m) => (m[0].startsWith("may_change") ? m[1].split(", ") : [m[1]]))) : [];
const inRust = existsSync(RUST) ? walk(RUST, /\.rs$/).flatMap((path) => [...read(path).matchAll(/\b(?:shown|said|key)!\(\s*("(?:[^"\\]|\\.)*")/g)].map((m) => JSON.parse(m[1]) as string)).concat(onCards) : [];


const holes = (text: string) => [...new Set(text.match(/\{\w+\}|<\/?\w+>/g) ?? [])].sort().join(" ");

describe("languages", () => {
  if (process.env.SCAN_PRINT) console.log(JSON.stringify(Object.fromEntries(sources.filter((s) => s.texts.size).map((s) => [s.file, [...s.texts].sort()]))));

  it("no new text outside t(), and the lists of what is left only shrink", () => {
    const problems: string[] = [];
    for (const s of sources) {
      const allowed = lists.find((l) => l.file === s.file);
      for (const text of s.texts) if (!allowed?.texts.includes(text)) problems.push(`${s.file}: write t(${JSON.stringify(text)}), with its French line in lang/fr/${allowed?.area ?? "<area>"}.json`);
    }
    for (const l of lists) {
      const found = sources.find((s) => s.file === l.file)?.texts;
      for (const text of l.texts) if (!found?.has(text)) problems.push(`${l.file}: ${JSON.stringify(text)} is no longer bare, remove it from lang/allowed/${l.area}.json`);
    }
    expect(problems).toEqual([]);
  });

  it("each file is in one list", () => {
    expect(lists.filter((l, i) => lists.findIndex((x) => x.file === l.file) !== i)).toEqual([]);
  });

  it("t() never runs when a file loads", () => {
    expect(sources.filter((s) => s.atLoad.length).map((s) => `${s.file}: ${s.atLoad.join(", ")}`)).toEqual([]);
  });

  it("each key is in one file, once", () => {
    const all = catalogue.flatMap((c) => [...c.raw.matchAll(/^ {2}("(?:[^"\\]|\\.)*"):/gm)].map((m) => JSON.parse(m[1]) as string));
    expect(all.length).toBe(keys.length);
    expect(all.filter((k, i) => all.indexOf(k) !== i)).toEqual([]);
  });

  it("each key is used; common.json may wait for its use while bare texts are left", () => {
    const used = new Set([...sources.flatMap((s) => [...s.literals]), ...inRust]);
    const waiting = lists.some((l) => l.texts.length) ? Object.keys(catalogue.find((c) => c.file === "lang/fr/common.json")!.lines) : [];
    expect(keys.filter((k) => !used.has(k) && !waiting.includes(k))).toEqual([]);
  });

  it("a French line keeps the values and tags of its key", () => {
    const lost = catalogue.flatMap((c) =>
      Object.entries(c.lines).flatMap(([key, value]) => (typeof value === "string" ? [value] : Object.values(value)).filter((text) => holes(text) !== holes(key.split("##")[0])).map((text) => `${c.file}: ${key} -> ${text}`)),
    );
    expect(lost).toEqual([]);
  });

  it("every language beside French has every line", () => {
    const others = readdirSync(__dirname).filter((name) => !["fr", "allowed"].includes(name) && statSync(join(__dirname, name)).isDirectory());
    for (const code of others) expect(check(code), code).toMatchObject({ missing: [], lost: [], unused: [] });
  });

  it("every sentence the server declares has its French line", () => {
    expect(inRust.filter((k) => !keys.includes(k))).toEqual([]);
  });

  it("no accented letter outside the languages' folders", () => {
    const outside = walk(SRC, /\.(tsx?|css)$/).filter((path) => !/^lang\/\w+\//.test(rel(path)));
    expect(outside.filter((path) => /(?![A-Za-z])\p{L}/u.test(read(path))).map(rel)).toEqual([]);
  });
});
