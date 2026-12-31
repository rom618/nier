/** `npm run lang -- new de` writes a language to fill in; `npm run lang -- check de` says what is left to do. */
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const LANG = join(import.meta.dirname, "../src/lang");

type Lines = Record<string, string | Record<string, string>>;

const files = () => readdirSync(join(LANG, "fr")).filter((f) => f.endsWith(".json")).sort();
const read = (code: string, file: string): Lines => (existsSync(join(LANG, code, file)) ? (JSON.parse(readFileSync(join(LANG, code, file), "utf8")) as Lines) : {});
const all = (code: string): Lines => Object.assign({}, ...files().map((f) => read(code, f)));
const texts = (line: Lines[string]) => (typeof line === "string" ? [line] : Object.values(line));
/** What follows `##` in a key tells two meanings apart and is never shown. */
const english = (key: string) => key.split("##")[0];
const holes = (text: string) => [...new Set(text.match(/\{\w+\}|<\/?\w+>/g) ?? [])].sort().join(" ");

export function check(code: string) {
  const wanted = Object.keys(all("fr"));
  const lines = all(code);
  const filled = wanted.filter((key) => key in lines && texts(lines[key]).every(Boolean));
  return {
    missing: wanted.filter((key) => !filled.includes(key)),
    same: filled.filter((key) => texts(lines[key]).at(-1) === english(key)),
    lost: filled.filter((key) => texts(lines[key]).some((text) => holes(text) !== holes(english(key)))),
    unused: Object.keys(lines).filter((key) => !wanted.includes(key)),
  };
}

const escaped = (text: string) => text.replace(/[^ -~]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

function create(code: string) {
  if (!/^[a-z]{2,3}$/.test(code) || code === "en" || existsSync(join(LANG, code))) throw new Error(`"${code}": give the two letters of a language Nier does not have yet`);
  const forms = new Intl.PluralRules(code).resolvedOptions().pluralCategories;
  mkdirSync(join(LANG, code));
  for (const file of files()) {
    const empty = Object.fromEntries(Object.entries(read("fr", file)).map(([key, line]) => [key, typeof line === "string" ? "" : Object.fromEntries(forms.map((form) => [form, ""]))]));
    writeFileSync(join(LANG, code, file), `${JSON.stringify(empty, null, 2)}\n`);
  }
  const names = files().map((f) => f.replace(".json", ""));
  writeFileSync(
    join(LANG, code, "index.ts"),
    `${names.map((n) => `import ${n} from "./${n}.json";`).join("\n")}\nimport type { Forms, Key } from "..";\n\nexport default { ${names.map((n) => `...${n}`).join(", ")} } satisfies Record<Key, string | Forms>;\n`,
  );
  const own = new Intl.DisplayNames([code], { type: "language" }).of(code) ?? code;
  const name = own.charAt(0).toLocaleUpperCase(code) + own.slice(1);
  const index = join(LANG, "index.ts");
  writeFileSync(index, readFileSync(index, "utf8").replace(/(const OTHERS = \{\n(?:  .*\n)*)\};/, (_, head: string) => `${head}  ${code}: { name: "${escaped(name)}", lines: () => import("./${code}") },\n};`));
  console.log(`src/lang/${code}: ${Object.keys(all(code)).length} lines to fill in, the English on the left, yours between the quotes on the right.\nThen: npm run lang -- check ${code}`);
}

function report(code: string) {
  if (!existsSync(join(LANG, code))) throw new Error(`no src/lang/${code}: npm run lang -- new ${code}`);
  const found = check(code);
  const said = { missing: "not filled in", lost: "lost or changed a {value} or a <tag>", unused: "no longer used, to delete", same: "the same as the English (fine for names)" };
  for (const [kind, words] of Object.entries(said) as [keyof typeof said, string][]) {
    console.log(`${found[kind].length} ${words}`);
    for (const key of found[kind]) console.log(`  ${JSON.stringify(key)}`);
  }
  if (found.missing.length || found.lost.length || found.unused.length) process.exitCode = 1;
}

if (process.argv[1] === import.meta.filename) {
  const [command, code] = process.argv.slice(2);
  if (command === "new" && code) create(code);
  else if (command === "check" && code) report(code);
  else console.log("npm run lang -- new <code>\nnpm run lang -- check <code>");
}
