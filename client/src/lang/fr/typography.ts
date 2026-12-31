import type { Lines } from "..";

const NBSP = "\u00a0";

/** Translators type plain spaces and apostrophes. Source Sans 3 has no narrow no-break space (U+202F), so every one is U+00A0. */
export function typography(text: string): string {
  return text
    .replace(/ (?=[:;!?»])|(?<=«) /g, NBSP)
    .replace(/(?<=[\d}]) (?=(?:%|€|\$|£|(?:Ko|Mo|Go|To|o|k|M|ms|min|s|h|j)(?![\p{L}'’])))/gu, NBSP)
    .replace(/(?<=\p{L})'(?=[\p{L}{<«])/gu, "\u2019");
}

export function typeset<L extends Lines>(lines: L): L {
  const set = (value: Lines[string]) => (typeof value === "string" ? typography(value) : Object.fromEntries(Object.entries(value).map(([form, text]) => [form, typography(text)])));
  return Object.fromEntries(Object.entries(lines).map(([key, value]) => [key, set(value)])) as L;
}
