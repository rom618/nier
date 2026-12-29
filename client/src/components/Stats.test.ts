import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { StatsAccountUse, StatsGroup, StatsPage, StatsTopic } from "../api/types";
import { set } from "../store/store";
import { Board, Stats } from "./Stats";

vi.mock("../store/store", async (original) => {
  const store = await original<typeof import("../store/store")>();
  return { ...store, useStore: <T>(selector: (s: ReturnType<typeof store.getState>) => T) => selector(store.getState()) };
});

const day0 = Date.UTC(2026, 11, 3);
const topic = (name: string, pct: number | null, eur: number | null, over: Partial<StatsTopic> = {}): StatsTopic => ({ name, pct, eur, warm_eur: null, conversations: null, models: null, ...over });

const group = (over: Partial<StatsGroup>): StatsGroup => ({
  key: "claude",
  label: "Claude",
  currency: "€ excl. tax",
  week_start_ms: day0,
  week_pct: 24.84,
  week_eur: 6.21,
  today_pct: 14.84,
  today_eur: 2,
  total_pct: 24.84,
  total_eur: 6.21,
  warm_pct: null,
  warm_eur: null,
  days: [],
  topics: [],
  outside: [],
  shared: null,
  accounts: [],
  ...over,
});

const pooled = (pending: boolean) =>
  group({
    days: [0, 0, 0, 0, 0, 10, 14.84].map((pct, i) => ({ ts: day0 + i * 86_400_000, pct, eur: pct / 4, topics: i === 6 ? [{ name: "garden-app", pct: 9.84, eur: 4 }] : [] })),
    topics: [topic("garden-app", 9.84, 4, { warm_eur: 0.38, conversations: 2, models: pending ? null : [{ model: "opus", pct: 7, eur: 3 }, { model: "haiku", pct: 2.84, eur: 1 }] })],
    outside: [{ label: "Outside Nier", hint: "", pct: 15, eur: 2.21 }],
    shared: { serving: 2, total: 3, banked: 0, on_credits: 0, caps: [], forecast: null, status: "green", why: null },
  });

const account = (i: number): StatsAccountUse => ({
  label: `Account ${"ABCDEF"[i]}`,
  week_pct: 10 + i,
  week_eur: 1 + i,
  week_resets_ms: day0 + 4 * 86_400_000,
  plan: { month_label: "November 2026", month_end_ms: day0, month_used: 210, capacity: 420, bonus: 28.57, unused: 22, price_eur: 20, rate: 0.0467, used: 426.57, used_eur: 19.91, net_eur: 0.31 },
});

const accounts = (count: number, over: Partial<StatsGroup> = {}) =>
  group({
    currency: "EUR",
    week_pct: null,
    week_eur: null,
    today_pct: null,
    today_eur: null,
    total_pct: 56,
    total_eur: 2.82,
    warm_pct: 1,
    warm_eur: 0.05,
    days: [{ ts: day0, pct: null, eur: null, topics: [{ name: "photo-sorter", pct: 9.8, eur: 0.49 }] }],
    topics: [topic("photo-sorter", 9.8, 0.49, { warm_eur: 0.05 })],
    outside: [
      { label: "Claude Code outside Nier", hint: "", pct: 43, eur: 2.17 },
      { label: "Not Claude Code", hint: "", pct: 3.2, eur: 0.16 },
    ],
    accounts: Array.from({ length: count }, (_, i) => account(i)),
    ...over,
  });

const noAccount = () =>
  group({
    currency: null,
    week_pct: null,
    week_eur: null,
    today_pct: null,
    today_eur: null,
    total_pct: null,
    total_eur: null,
    days: [
      { ts: day0, pct: null, eur: null, topics: [{ name: "photo-sorter", pct: null, eur: null }] },
      { ts: day0 + 86_400_000, pct: null, eur: null, topics: [] },
    ],
    topics: [topic("photo-sorter", null, null)],
  });

const page = (groups: StatsGroup[], pending = false): StatsPage => ({ group_label: "Engine family", groups, pending });
const html = (p: StatsPage) => renderToStaticMarkup(createElement(Board, { page: p }));
const count = (out: string, part: string) => out.split(part).length - 1;

describe("Stats page", () => {
  it("shows a pool group with its week, days, shared card, topics, outside and total, one decimal everywhere", () => {
    const out = html(page([pooled(false), group({ key: "codex", label: "Codex", topics: [topic("trail-map", 3, 1)] })]));
    expect(out).toContain("of an account used since Monday, 6.21 € excl. tax. Last 7 days 24.8%. Today 14.8%, 2.00 € excl. tax");
    expect(out).toContain("Claude, since Monday, 2 conversations");
    expect(out).toMatch(/id="statsSeg".*data-group="codex"/);
    expect(out).toMatch(/class="srow dtopics".*garden-app 9\.8%.*Outside Nier 5\.0%/);
    expect(out).toContain("2 of 3 accounts serving");
    expect(out).not.toContain(">trail-map<");
    expect(out).toMatch(/aria-label="Opus 7\.0%, 3\.00 €; Haiku 2\.8%, 1\.00 €"/);
    expect(out).toMatch(/id="modelLegend".*>Opus<.*>Haiku</);
    expect(out).toMatch(/data-outside="Outside Nier".*<span class="num">15\.0<\/span><span class="eur">2\.21<\/span>/);
    expect(out).toMatch(/class="srow total".*<span class="num">24\.8<\/span><span class="eur">6\.21<\/span><span class="eur wm">0\.38</);
    for (const id of ["monthCard", "ledgerBox", "warmNote", "class=\"accts\""]) expect(out).not.toContain(id);
  });

  it("names and orders the tabs and texts as the header does, whatever the server's labels", () => {
    const named = (key: string, label: string) => group({ key, label });
    const out = html(page([named("other", "Other"), named("antigravity", "Antigravity"), named("codex", "Codex"), named("claude", "Claude")]));
    expect([...out.matchAll(/data-group="(\w+)" aria-pressed="(\w+)">(?:<i[^>]*><\/i>)?([^<]*)</g)].map((m) => m.slice(1))).toEqual([
      ["claude", "true", "Claude"],
      ["codex", "false", "OpenAI"],
      ["antigravity", "false", "Gemini"],
      ["other", "false", "Other"],
    ]);
    expect(html(page([named("codex", "Codex")]))).toContain("OpenAI, last 7 days");
  });

  it("shows no limit line and no 0% when no account is known", () => {
    const out = html(page([noAccount()]));
    for (const id of ["weekCard", "monthCard", "ledgerBox", "statsSeg", "class=\"split\"", "0.0", "class=\"srow total\""]) expect(out).not.toContain(id);
    expect(out).toContain(">photo-sorter<");
    expect(out).toContain("Claude, last 7 days");
    expect(out).toContain("No account limit is known.");
  });

  it("shows one account as a limit line without its name", () => {
    const out = html(page([accounts(1)]));
    expect(out).toContain("of this week&#x27;s limit used, resets ");
    expect(out).not.toContain("Account A");
    expect(out).not.toContain("class=\"accts\"");
    expect(out).toContain("Last 7 days, Nier only");
    expect(out).not.toContain("dout");
    expect(out).toContain("Claude, since the last reset");
    expect(out).toMatch(/id="monthCard".*50\.0%.*210\.0% of 420\.0% of a week/);
    expect(out).toContain("Warming cost 1.0%, 0.05 EUR");
    expect(out).toMatch(/id="ledger".*20\.00 EUR.*420\.00%.*\+0\.31 EUR/);
    expect(out).toMatch(/Claude Code outside Nier.*Not Claude Code.*class="srow total".*56\.0/);
  });

  it("shows one limit line per account, then one day table and one topic table", () => {
    for (const n of [2, 6]) {
      const out = html(page([accounts(n)]));
      const week = out.slice(out.indexOf('id="weekCard"'), out.indexOf('id="dayTable"'));
      expect(count(week, "resets ")).toBe(n);
      expect(week).toContain(`Account ${"ABCDEF"[n - 1]}`);
      expect(count(out, 'id="dayTable"')).toBe(1);
      expect(count(out, 'id="topicTable"')).toBe(1);
      expect(count(out, 'class="lh"')).toBe(n);
      expect(out).not.toContain("statsSeg");
      expect(out).not.toContain("different plan prices");
    }
    const two = accounts(2);
    two.accounts[1].plan!.price_eur = 108;
    expect(html(page([two]))).toContain("different plan prices");
  });

  it("leaves out the day table and the legend when the data is absent", () => {
    const out = html(page([group({ topics: [topic("garden-app", 1, 1)] })]));
    expect(out).not.toContain("dayTable");
    expect(out).not.toContain("modelLegend");
    expect(html(page([pooled(true)], true))).not.toContain("modelLegend");
  });

  const counted = (over: Partial<StatsGroup> = {}) =>
    group({
      currency: null,
      week_pct: null,
      week_eur: null,
      today_pct: null,
      today_eur: null,
      total_pct: null,
      total_eur: null,
      tokens: 1_200_000,
      cache_read_tokens: 14_000_000,
      days: [0, 1].map((i) => ({ ts: day0 + i * 86_400_000, pct: null, eur: null, tokens: i * 500_000, cache_read_tokens: i * 2_000_000, topics: i ? [{ name: "garden-app", pct: null, eur: null, tokens: 500_000, cache_read_tokens: 2_000_000 }] : [] })),
      topics: [topic("garden-app", null, null, { tokens: 900_000, cache_read_tokens: 10_000_000, models: [{ model: "opus", pct: null, eur: null, tokens: 600_000 }, { model: "sonnet", pct: null, eur: null, tokens: 300_000 }] })],
      ...over,
    });

  it("shows tokens and shares, never a limit share or a price, for a plain sign-in", () => {
    const out = html(page([counted()]));
    expect(out).toContain("<b>1.2M</b><span>new tokens in the last 7 days, 14.0M re-read from the cache</span>");
    expect(out).toContain(">garden-app 500.0k<");
    expect(out).toContain('<span class="num">75.0%</span><span class="eur">900.0k</span><span class="eur wm">10.0M</span>');
    expect(out).toContain('aria-label="Opus 600.0k; Sonnet 300.0k"');
    expect(out).toContain("Claude, last 7 days");
    expect(out).toContain("Sub-agents included. Not what you run outside Nier.");
    expect(html(page([counted({ key: "antigravity" })]))).toContain("Main conversations only");
    for (const text of ["€", "EUR", "warm-up", "Outside Nier", "monthCard", "No account limit"]) expect(out).not.toContain(text);
  });

  it("starts the week of a plain sign-in at the limit's own window when its reset is known", () => {
    const out = html(page([counted({ accounts: [{ label: null, week_pct: null, week_eur: null, week_resets_ms: day0 + 4 * 86_400_000, plan: null }] })]));
    expect(out).toContain("new tokens since this week&#x27;s limit started, resets ");
    expect(out).toContain("Claude, since the last reset");
  });

  it("says when there is nothing", () => {
    expect(html(page([]))).toContain("No usage data yet.");
    const view = () => renderToStaticMarkup(createElement(Stats));
    expect(view()).toContain("No usage data yet.");
    set({ stats: { model: "stats", page: page([accounts(1)]) } });
    expect(view()).toContain("Month ledger");
  });
});

describe("a plain sign-in", () => {
  const share = (name: string, pct: number | null, eur: number | null) => topic(name, pct, eur, { warm_eur: eur === null ? null : 0, models: [{ model: "opus", pct, eur }] });
  const metered = (over: Partial<StatsGroup> = {}) =>
    group({
      currency: "$",
      week_pct: null,
      week_eur: null,
      today_pct: null,
      today_eur: null,
      total_pct: 41,
      total_eur: 9.26,
      warm_eur: 0,
      about: "topics",
      warms: false,
      days: [{ ts: day0, pct: null, eur: null, topics: [] }, { ts: day0 + 86_400_000, pct: 9, eur: 2.03, topics: [{ name: "garden-app", pct: 8, eur: 1.81 }] }],
      topics: [share("garden-app", 36.5, 8.24)],
      outside: [{ label: "Outside Nier", hint: "h", pct: 4.5, eur: 1.02 }],
      accounts: [{ label: null, week_pct: 41, week_eur: 9.26, week_resets_ms: day0 + 4 * 86_400_000, plan: null }],
      ...over,
    });

  it("shows the engine's week with its money, the split as about, and what no topic holds", () => {
    const out = html(page([metered()]));
    expect(out).toContain("<b>41.0%</b><span>of this week&#x27;s limit used, resets ");
    expect(out).toContain(", $9.26</span>");
    for (const text of ["Last 7 days (per topic: about)", ">about %</span>", ">about $</span>", "Use on claude.ai, your phone or another computer is spread over the topics. Nothing is kept warm with this sign-in."]) expect(out).toContain(text);
    expect(out).toMatch(/class="srow total".*<span class="num">41\.0<\/span><span class="eur">9\.26<\/span><span class="eur wm">0\.00</);
    expect(out).toMatch(/title="about garden-app \$1\.81">garden-app 8\.0%.*title="about Outside Nier \$0\.22"/);
    expect(out).toContain('aria-label="Opus about 100%"');
    expect(out).not.toContain("price not known");
  });

  it("keeps a day before the first reading blank and shows no money without a price", () => {
    const out = html(page([metered({ currency: null, total_eur: null, warm_eur: null, topics: [topic("garden-app", 36.5, null, { models: [{ model: "opus", pct: 36.5, eur: null }] })], outside: [], accounts: [{ label: null, week_pct: 41, week_eur: null, week_resets_ms: null, plan: null }], days: [{ ts: day0, pct: null, eur: null, topics: [] }, { ts: day0 + 86_400_000, pct: 9, eur: null, topics: [{ name: "garden-app", pct: 8, eur: null }] }] })]));
    expect(out).not.toContain("0.00");
    expect(out).not.toContain("$");
    expect(out).toContain('<span class="num"></span><span class="eur"></span>');
    expect(out).toContain("Outside Nier 1.0%");
  });

  it("says price not known instead of a figure", () => {
    const out = html(page([metered({ topics: [share("recipe-box", null, null)], days: [{ ts: day0, pct: 9, eur: 2.03, topics: [{ name: "recipe-box", pct: null, eur: null }] }] })]));
    expect(out).toContain('<span class="when">price not known</span>');
    expect(out).toContain(">recipe-box price not known<");
    expect(out).not.toContain("Outside Nier ");
  });

  it("shows an API key's money as about, with no share of a limit", () => {
    const out = html(page([metered({ about: "money", week_eur: 32.5, today_eur: 3.05, total_pct: null, total_eur: 32.5, accounts: [], outside: [], days: [{ ts: day0, pct: null, eur: 3.05, topics: [{ name: "garden-app", pct: null, eur: 3.05 }] }], topics: [topic("garden-app", null, 15.6, { warm_eur: 0, models: [{ model: "opus", pct: null, eur: 15.6 }] })] })]));
    expect(out).toContain("<b>$32.50</b><span>about, in the last 7 days. Today $3.05</span>");
    expect(out).toContain('title="An API key has no limit, so there is no %."');
    expect(out).toMatch(/class="srow total".*<span class="num">–<\/span><span class="eur">32\.50<\/span><span class="eur wm">0\.00</);
    expect(out).toContain("garden-app $3.05");
    expect(out).toContain("Nothing is kept warm with this sign-in.");
    expect(out).not.toContain("claude.ai");
  });
});
