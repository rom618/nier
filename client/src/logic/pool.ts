import type { PoolCap, PoolFamily, StatsDay, StatsTopic } from "../api/types";

export const FAMILY_OF_ENGINE: Record<string, string> = { "claude-code": "claude", codex: "codex", agy: "antigravity" };

export const FAMILY_OF_PROVIDER: Record<string, string> = { "ccflare-claude-code": "claude", "ccflare-codex": "codex" };

export function familyOf(engine: string | null | undefined, provider?: string | null): string | undefined {
  if (engine === "pi") return provider ? FAMILY_OF_PROVIDER[provider] : undefined;
  return FAMILY_OF_ENGINE[engine ?? "claude-code"];
}

export const familyFor = (families: PoolFamily[], engine: string | null | undefined, provider?: string | null): PoolFamily | undefined => families.find((f) => f.name === familyOf(engine, provider)) ?? families[0];

export const familyLabel = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);

const ENGINE_NAMES: Record<string, string> = { claude: "Claude", codex: "OpenAI", antigravity: "Gemini" };

export const engineName = (family: string) => ENGINE_NAMES[family] ?? (family === "pi" ? family : familyLabel(family));

export const isEngine = (family: string) => family in ENGINE_NAMES;

export function byEngine<T>(list: T[], family: (x: T) => string): T[] {
  const order = Object.keys(ENGINE_NAMES);
  const rank = (x: T) => (family(x) in ENGINE_NAMES ? order.indexOf(family(x)) : order.length);
  return [...list].sort((a, b) => rank(a) - rank(b));
}

export const pct = (p: number) => `${p.toFixed(1)}%`;

export const eurExclTax = (x: number) => `${x.toFixed(2)} € excl. tax`;

export const last7Pct = (f: PoolFamily) => f.days.reduce((s, d) => s + d.account_pct, 0);

function dayTime(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function day(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

export function poolLine(f: Pick<PoolFamily, "serving" | "total" | "forecast">): string {
  const lasts = f.forecast?.dry_at ? `runs dry around ${dayTime(f.forecast.dry_at)}` : "lasts until reset";
  return `${f.serving} of ${f.total} accounts serving · ${lasts}`;
}

export const leftPct = (f: PoolFamily) => (f.forecast ? `${Math.max(0, Math.round(f.forecast.left_accounts * 100))}%` : "unknown");

export const poolLeft = (f: PoolFamily) => (f.forecast ? `${leftPct(f)} left` : "left unknown");

export const poolEmpty = (f: PoolFamily) => f.total === 0 || f.serving === 0;

export const poolFigure = (f: PoolFamily) => (poolEmpty(f) ? "no account" : f.forecast ? leftPct(f) : "-");

export function poolTone(f: PoolFamily): "" | "amber" | "red" {
  if (f.status === "red" || poolEmpty(f) || (f.forecast && f.forecast.left_accounts <= 0)) return "red";
  return f.status === "amber" ? "amber" : "";
}

export function engineSentence(f: PoolFamily, current: boolean): string {
  return `${engineName(f.name)}${current ? ", this conversation" : ""}: today ${pct(f.today_pct)} of an account, this week since Monday ${pct(f.week_pct)} of an account, shared pool ${poolLeft(f)}, ${f.status}${f.why ? `, ${f.why}` : ""}.`;
}

function allEnginesRows(families: PoolFamily[]): TipRow[] {
  if (families.length < 2) return [];
  const sum = (of: (f: PoolFamily) => number) => pct(families.reduce((s, f) => s + of(f), 0));
  return [{ key: "all", b: "All engines", em: `today ${sum((f) => f.today_pct)} · week ${sum((f) => f.week_pct)} of an account`, span: "" }];
}

export function capText(c: PoolCap): string {
  return `${c.name ? `${c.name} ` : ""}${pct(c.used_pct)} used${c.resets_at ? `, resets ${day(c.resets_at)}` : ""}`;
}

export function capsLine(f: PoolFamily): string {
  return f.caps.length ? f.caps.map(capText).join(" · ") : "none";
}

export interface TipRow {
  key: string;
  b: string;
  em: string;
  span: string;
  engine?: string;
}

export function poolTipRows(f: PoolFamily, families: PoolFamily[]): TipRow[] {
  return [
    ...allEnginesRows(families),
    { key: "today", engine: f.name, b: `Today, ${engineName(f.name)}`, em: `${pct(f.today_pct)} of an account · ${eurExclTax(f.today_eur)}`, span: "" },
    { key: "week", b: "This week (since Monday)", em: `${pct(f.week_pct)} of an account · ${eurExclTax(f.week_eur)}`, span: "" },
    { key: "last7", b: "Last 7 days", em: pct(last7Pct(f)), span: "" },
    ...byEngine(families, (x) => x.name).map((x) => ({ key: `pool-${x.name}`, engine: x.name, b: `Pool, ${engineName(x.name)}`, em: `${poolLeft(x)}${x.forecast ? ", 100% = one account's full week" : ""} · ${poolLine(x)}${x.why ? ` · ${x.why}` : ""}`, span: "" })),
    { key: "caps", b: "Your caps", em: capsLine(f), span: "" },
  ];
}

export function forecastText(f: Pick<PoolFamily, "forecast">): string {
  const fc = f.forecast;
  if (!fc) return "No forecast for this pool.";
  const left = `About ${fc.left_accounts.toFixed(1)} accounts of this week are left`;
  const dry = fc.dry_at ? `, the pool runs dry around ${dayTime(fc.dry_at)}${fc.shortfall_pct ? `, ${pct(fc.shortfall_pct)} of an account short` : ""}` : ", enough until the reset";
  const banked = fc.holds_with_banked ? " thanks to banked resets" : "";
  const next = fc.next_week_needed !== null && fc.next_week_have !== null ? ` Next week needs ${fc.next_week_needed.toFixed(1)} accounts, ${fc.next_week_have.toFixed(1)} are planned.` : "";
  return `${left}${dry}${banked}.${next}`;
}

export interface DaySlice {
  name: string;
  pct: number | null;
  eur: number | null;
  tokens?: number | null;
  outside: boolean;
}

export function sumKnown<T>(list: T[], of: (x: T) => number | null): number | null {
  return list.reduce<number | null>((s, x) => {
    const v = of(x);
    return s === null || v === null ? null : s + v;
  }, 0);
}

export const sizeOf = (x: { pct: number | null; eur: number | null; tokens?: number | null }) => x.pct ?? x.eur ?? x.tokens ?? 0;

/** The engines whose own sign-in has a plan or a meter, and whose sub-agents Nier counts. */
export const PROVIDERS: Record<string, { name: string; site: string }> = { claude: { name: "Claude", site: "claude.ai" }, codex: { name: "OpenAI", site: "chatgpt.com" } };

/** `estimated`, for a plain sign-in: what no topic holds shows without money, and never when a topic's share is unknown. */
export function daySlices(day: StatsDay, estimated = false): DaySlice[] {
  const slices: DaySlice[] = [...day.topics].sort((a, b) => sizeOf(b) - sizeOf(a) || (b.eur ?? 0) - (a.eur ?? 0)).map((d) => ({ name: d.name, pct: d.pct, eur: d.eur, ...(d.tokens != null && { tokens: d.tokens }), outside: false }));
  const pctIn = sumKnown(day.topics, (d) => d.pct);
  const eurIn = sumKnown(day.topics, (d) => d.eur);
  if (estimated) {
    const pct = day.pct === null || day.topics.some((t) => t.pct === null) ? 0 : day.pct - (pctIn ?? 0);
    if (pct >= 0.05) slices.push({ name: "Outside Nier", pct, eur: day.eur === null ? null : day.eur - (eurIn ?? 0), outside: true });
    return slices;
  }
  if (day.pct === null || day.eur === null || pctIn === null || eurIn === null) return slices;
  const rest = { pct: Math.max(0, day.pct - pctIn), eur: Math.max(0, day.eur - eurIn) };
  if (rest.pct >= 0.05 || rest.eur >= 0.005) slices.push({ name: "Outside Nier", ...rest, outside: true });
  return slices;
}

const TIER_COLORS: Record<string, string> = { opus: "var(--m-opus)", sonnet: "var(--m-sonnet)", haiku: "var(--m-haiku)" };
const OTHER_COLORS = ["var(--code-title)", "var(--code-keyword)", "var(--code-string)", "var(--attn)"];

export function modelColors(labels: string[]): Record<string, string> {
  const others = labels.filter((l) => !TIER_COLORS[l]);
  return Object.fromEntries(labels.map((l) => [l, TIER_COLORS[l] ?? OTHER_COLORS[others.indexOf(l) % OTHER_COLORS.length]]));
}

export const modelName = (label: string) => (TIER_COLORS[label] ? familyLabel(label) : label);

export function topicModels(rows: StatsTopic[]): string[] {
  const seen: string[] = [];
  for (const r of rows) for (const m of r.models ?? []) if (!seen.includes(m.model)) seen.push(m.model);
  const rank = (l: string) => (l in TIER_COLORS ? Object.keys(TIER_COLORS).indexOf(l) : 3);
  return seen.sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}
