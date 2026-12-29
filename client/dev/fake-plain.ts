import type { PlanPrice, StatsGroup } from "../src/api/types";

const DAY = 86_400_000;
const NAMES = ["garden-app", "photo-sorter", "recipe-box", "trail-map"];
const MODELS: [string, number][][] = [[["opus", 62], ["sonnet", 38]], [["sonnet", 90], ["haiku", 10]], [["opus", 100]], [["sonnet", 86], ["haiku", 14]]];
const PER_PCT = 9.26 / 41;

export const fakePlanPrices: PlanPrice[] = [];

export function saveFakePlanPrice(engine: string, price: number | null, currency: string): PlanPrice[] {
  const i = fakePlanPrices.findIndex((p) => p.engine === engine);
  if (i >= 0) fakePlanPrices.splice(i, 1);
  if (price !== null) fakePlanPrices.push({ engine, price, currency });
  return fakePlanPrices;
}

const midnight = (now: number) => new Date(now).setHours(0, 0, 0, 0);
const sum = (list: number[]) => list.reduce((s, x) => s + x, 0);
const bare = { week_pct: null, week_eur: null, today_pct: null, today_eur: null, warm_pct: null, shared: null, warms: false } as const;

/** A subscription: the engine's week split by topic, `unpriced` one topic that ran a model without a listed price. */
export function signInGroup(now: number, price: PlanPrice | undefined, unpriced: boolean): StatsGroup {
  const rate = price ? (PER_PCT * price.price) / 100 : null;
  const money = (pct: number | null) => (rate === null || pct === null ? null : pct * rate);
  const shares = [0.42, 0.27, 0.13, 0.07];
  const days = [9, 14, 0, 6, 19, 13, 6];
  const week = [17.2, 11.1, 5.3, 2.9];
  const known = (i: number, pct: number) => (unpriced && i === 2 ? null : pct);
  return {
    ...bare,
    key: "claude", label: "Claude", about: "topics", currency: price?.currency ?? null, week_start_ms: now - 6 * DAY,
    total_pct: 41, total_eur: money(41), warm_eur: money(0),
    days: days.map((x, i) => ({
      ts: midnight(now) - (6 - i) * DAY, pct: x, eur: money(x),
      topics: x ? NAMES.map((name, t) => ({ name, pct: known(t, x * shares[t]), eur: money(known(t, x * shares[t])) })) : [],
    })),
    topics: NAMES.map((name, t) => ({
      name, pct: known(t, week[t]), eur: money(known(t, week[t])), warm_eur: money(0), conversations: null,
      models: MODELS[t].map(([model, share]) => ({ model, pct: known(t, (week[t] * share) / 100), eur: money(known(t, (week[t] * share) / 100)) })),
    })),
    outside: [{ label: "Outside Nier", hint: "Claude Code sessions on this computer that no topic holds", pct: 41 - sum(week), eur: money(41 - sum(week)) }],
    accounts: [{ label: null, week_pct: 41, week_eur: money(41), week_resets_ms: now + 4 * DAY, plan: null }],
  };
}

/** An API key: the money of Claude Code's own figure, no limit. */
export function apiKeyGroup(now: number): StatsGroup {
  const days = [4.1, 6.85, 0, 2.9, 9.4, 6.2, 3.05];
  const shares = [0.48, 0.3, 0.14, 0.08];
  const week = [15.6, 9.75, 4.55, 2.6];
  return {
    ...bare,
    key: "claude", label: "Claude", about: "money", currency: "$", week_start_ms: midnight(now) - 6 * DAY,
    week_eur: sum(days), today_eur: days[6], total_pct: null, total_eur: sum(days), warm_eur: 0,
    days: days.map((x, i) => ({ ts: midnight(now) - (6 - i) * DAY, pct: null, eur: x, topics: x ? NAMES.map((name, t) => ({ name, pct: null, eur: x * shares[t] })) : [] })),
    topics: NAMES.map((name, t) => ({ name, pct: null, eur: week[t], warm_eur: 0, conversations: null, models: MODELS[t].map(([model, share]) => ({ model, pct: null, eur: (week[t] * share) / 100 })) })),
    outside: [],
    accounts: [],
  };
}
