import type { AccountUsage, EngineUsage, OutAccount, UsageView } from "../src/api/types";

/** Invented accounts: name, % left of the 5 hours and of the week, % used of the plan month. */
const ACCOUNTS: [string, number, number, number][] = [
  ["Nova", 88, 40, 31],
  ["Vega", 100, 80, 12],
  ["Lyra", 66, 65, 44],
  ["Orion", 19, 10, 77],
  ["Rigel", 100, 100, 3],
  ["Mira", 45, 15, 69],
  ["Atlas", 70, 90, 20],
  ["Kite", 80, 80, 8],
  ["Juno", 55, 75, 35],
  ["Sol", 90, 70, 15],
  ["Echo", 100, 60, 50],
  ["Pico", 35, 55, 60],
];

const MIN = 60_000;
const DAY = 1440 * MIN;

function account(name: string | null, fiveLeft: number, weekLeft: number, month: number | null, i: number): AccountUsage {
  const now = Date.now();
  const windows = [
    { key: "5h", used_pct: 100 - fiveLeft, resets_at: now + (130 + i * 45) * MIN },
    { key: "7d", used_pct: 100 - weekLeft, resets_at: now + 3 * DAY + i * 180 * MIN },
  ];
  if (month !== null) windows.push({ key: "month", used_pct: month, resets_at: now + 20 * DAY });
  return { name, state: { kind: "read" }, read_at: now, windows };
}

const many = (count: number) => ACCOUNTS.slice(0, count).map(([name, five, week, month], i) => account(name, five, week, month, i));

type Over = Partial<Pick<EngineUsage, "key" | "label" | "from" | "status" | "why">> & { out?: OutAccount[] };

function engine(accounts: AccountUsage[], over: Over = {}): EngineUsage {
  const out = over.out ?? [];
  const counted = accounts.filter((a) => a.state.kind === "read" && a.windows.length && !out.some((o) => o.name === a.name));
  const left = counted.length ? counted.reduce((s, a) => s + 100 - a.windows.find((w) => w.key === "7d")!.used_pct, 0) : null;
  const none = out.length === accounts.length;
  return { key: "claude", label: "Claude", from: "proxy", status: none ? "red" : left === null ? "unknown" : "green", why: null, pool: null, ...over, accounts, out, none_available: none, left_pct: left };
}

const signedOut = (name: string | null, how: string): AccountUsage => ({ name, state: { kind: "signed_out", how }, read_at: null, windows: [] });

const codex = () => engine([account(null, 100, 99, null, 2)], { key: "codex", label: "OpenAI", from: "sign_in" });

/** The usage service reads only the week of a Gemini account. */
const weekOnly = (a: AccountUsage): AccountUsage => ({ ...a, windows: a.windows.filter((w) => w.key !== "5h") });

const gemini = () => engine([weekOnly(account(null, 100, 97, null, 3))], { key: "antigravity", label: "Gemini", from: "sign_in" });

const CASES: Record<string, () => EngineUsage[]> = {
  "week-spent": () => {
    const spent = weekOnly(account("Mira", 100, 0, null, 1));
    return [engine(many(1)), engine([spent], { key: "antigravity", label: "Gemini", why: "the weekly limit is reached", out: [{ name: "Mira", reason: { kind: "limit", window: "7d" }, until: spent.windows[0].resets_at }] })];
  },
  "signed-out": () => [engine([signedOut(null, "claude auth login")], { from: "sign_in", why: "signed out: run `claude auth login`", out: [{ name: null, reason: { kind: "signed_out", how: "claude auth login" }, until: null }] })],
  limit: () => {
    const spent = account(null, 0, 62, null, 0);
    return [engine([spent], { from: "sign_in", why: "the 5-hour limit is reached", out: [{ name: null, reason: { kind: "limit", window: "5h" }, until: spent.windows[0].resets_at }] })];
  },
  one: () => [engine([account(null, 88, 62, null, 0)], { from: "sign_in" })],
  two: () => [engine([account("Nova", 8, 40, 31, 0), account("Vega", 35, 60, 12, 1)], { status: "amber", why: "the best account has used 65% of its 5 hours" })],
  six: () => [engine(many(6))],
  twelve: () => [engine(many(12))],
  engines: () => [engine(many(12)), codex(), gemini()],
  "one-out": () => {
    const list = many(6);
    list[4] = { name: "Rigel", state: { kind: "not_serving" }, read_at: Date.now(), windows: [] };
    return [engine(list, { status: "amber", why: "Rigel not serving: not counted", out: [{ name: "Rigel", reason: { kind: "not_serving" }, until: null }] })];
  },
  none: () => {
    const until = Date.now() + 95 * MIN;
    const vega = account("Vega", 0, 40, 12, 1);
    vega.windows[0].resets_at = until;
    return [
      engine([signedOut("Nova", "claude auth login"), vega], {
        why: "no account available",
        out: [
          { name: "Nova", reason: { kind: "signed_out", how: "claude auth login" }, until: null },
          { name: "Vega", reason: { kind: "limit", window: "5h" }, until },
        ],
      }),
    ];
  },
  empty: () => [engine([], { why: "no account on the usage service: add one there or sign one in" })],
};

export const headerCase = (name: string): UsageView => ({ engines: CASES[name]() });

/** The account the fake service says served every conversation, and the one the next message goes to. */
export function caseThreads(name: string) {
  const engines = CASES[name]();
  if (engines[0].accounts.length < 2) return [];
  return Array.from({ length: 60 }, (_, i) => ({ thread_id: i + 1, account: "Nova", last_at: Date.now(), next: name === "two" ? "Vega" : null, reason: name === "two" ? "current_limited" : null, sticky_until: null }));
}
