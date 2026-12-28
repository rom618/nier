import { describe, expect, it } from "vitest";
import type { PoolFamily } from "../api/types";
import { accountTipRows } from "../components/UsageMeter";
import { byEngine, capsLine, poolFigure, poolLeft, poolTone, daySlices, engineName, engineSentence, familyFor, forecastText, last7Pct, leftPct, modelColors, pct, poolLine, poolTipRows, topicModels } from "./pool";

const family = (over: Partial<PoolFamily> = {}): PoolFamily => ({
  name: "claude",
  today_pct: 38.4,
  today_eur: 4.1,
  week_pct: 27.9,
  week_eur: 3.1,
  days: [13.6, 5.8, 4.6, 0, 0, 13.1, 14.8].map((account_pct, i) => ({ ts: Date.UTC(2026, 11, 2 + i), account_pct, eur: account_pct / 10 })),
  serving: 5,
  total: 7,
  on_credits: 0,
  banked: 2,
  caps: [],
  forecast: { left_accounts: 3.9, dry_at: null, shortfall_pct: 0, holds_with_banked: false, next_week_needed: 6, next_week_have: 5 },
  status: "green",
  why: null,
  ...over,
});

describe("pool usage", () => {
  it("picks the family of the open topic's engine, else the first one", () => {
    const list = [family(), family({ name: "codex" })];
    expect(familyFor(list, "codex")?.name).toBe("codex");
    expect(familyFor(list, "claude-code")?.name).toBe("claude");
    expect(familyFor(list, "pi")?.name).toBe("claude");
    expect(familyFor(list, "pi", "ccflare-codex")?.name).toBe("codex");
    expect(familyFor(list, "pi", "ccflare-claude-code")?.name).toBe("claude");
    expect(familyFor(list, "pi", "ccflare-openai")?.name).toBe("claude");
    expect(familyFor(list, "claude-code", "ccflare-codex")?.name).toBe("claude");
    expect(familyFor(list, null)?.name).toBe("claude");
    expect(familyFor([], "codex")).toBeUndefined();
    const withGemini = [family(), family({ name: "antigravity" })];
    expect(familyFor(withGemini, "agy")?.name).toBe("antigravity");
    expect(familyFor(list, "agy")?.name).toBe("claude");
  });

  it("says the week in percent of an account and sums the last 7 days apart", () => {
    expect(pct(27.9)).toBe("27.9%");
    expect(pct(4)).toBe("4.0%");
    expect(pct(38.44)).toBe("38.4%");
    expect(last7Pct(family())).toBeCloseTo(51.9);
  });

  it("words the tooltip in plain lines", () => {
    expect(poolTipRows(family(), [family({ name: "antigravity", forecast: null }), family({ name: "codex" }), family()]).map((r) => `${r.b}: ${r.em}`)).toEqual([
      "All engines: today 115.2% · week 83.7% of an account",
      "Today, Claude: 38.4% of an account · 4.10 € excl. tax",
      "This week (since Monday): 27.9% of an account · 3.10 € excl. tax",
      "Last 7 days: 51.9%",
      "Pool, Claude: 390% left, 100% is one account's week · 5 of 7 accounts serving · lasts until reset",
      "Pool, OpenAI: 390% left, 100% is one account's week · 5 of 7 accounts serving · lasts until reset",
      "Pool, Gemini: left unknown · 5 of 7 accounts serving · lasts until reset",
      "Your caps: none",
    ]);
  });

  it("says what the shared pool has left in the unit of today and week", () => {
    const forecast = family().forecast!;
    expect(poolLeft(family())).toBe("390% left");
    expect(poolLeft(family({ forecast: { ...forecast, left_accounts: 0.456 } }))).toBe("46% left");
    expect(poolLeft(family({ forecast: { ...forecast, left_accounts: -0.2 } }))).toBe("0% left");
    expect(poolLeft(family({ forecast: null }))).toBe("left unknown");
    expect(leftPct(family())).toBe("390%");
    expect(leftPct(family({ forecast: null }))).toBe("unknown");
  });

  it("lists the engines in one fixed order, an unknown one last under its own name", () => {
    const list = ["other", "antigravity", "codex", "claude"].map((name) => family({ name }));
    expect(byEngine(list, (f) => f.name).map((f) => engineName(f.name))).toEqual(["Claude", "OpenAI", "Gemini", "Other"]);
  });

  it("sums the unrounded values of every engine, none with a single one", () => {
    const rows = poolTipRows(family(), [family({ today_pct: 0.04, week_pct: 1.04 }), family({ name: "codex", today_pct: 0.04, week_pct: 1.04 }), family({ name: "antigravity", today_pct: 0, week_pct: 0 })]);
    expect(rows[0]!.em).toBe("today 0.1% · week 2.1% of an account");
    expect(poolTipRows(family(), [family()]).map((r) => r.key)).not.toContain("all");
  });

  it("gives the pool figure and its colour from the status", () => {
    const forecast = family().forecast!;
    expect(poolFigure(family())).toBe("390%");
    expect(poolFigure(family({ forecast: null }))).toBe("-");
    expect(poolTone(family())).toBe("");
    expect(poolTone(family({ status: "amber" }))).toBe("amber");
    expect(poolTone(family({ status: "red" }))).toBe("red");
    expect(poolTone(family({ status: "amber", forecast: { ...forecast, left_accounts: 0 } }))).toBe("red");
    expect(poolTone(family({ forecast: null }))).toBe("");
  });

  it("says one sentence per engine, marking the conversation's", () => {
    expect(engineSentence(family(), true)).toBe("Claude, this conversation: today 38.4% of an account, this week since Monday 27.9% of an account, shared pool 390% left, green.");
    expect(engineSentence(family({ name: "codex", status: "amber", why: "short" }), false)).toMatch(/^OpenAI: .*, amber, short\.$/);
  });

  it("names a dry date and each cap", () => {
    const dry = Date.UTC(2026, 11, 9, 13, 0);
    expect(poolLine(family({ forecast: { ...family().forecast!, dry_at: dry } }))).toMatch(/^5 of 7 accounts serving · runs dry around /);
    expect(capsLine(family({ caps: [{ name: "weekly", used_pct: 92.4, resets_at: null }, { name: "", used_pct: 10, resets_at: dry }] }))).toMatch(/^weekly 92.4% used · 10.0% used, resets /);
  });

  it("explains the forecast", () => {
    expect(forecastText(family())).toBe("About 3.9 accounts of this week are left, enough until the reset. Next week needs 6.0 accounts, 5.0 are planned.");
    expect(forecastText(family({ forecast: null }))).toBe("No forecast for this pool.");
    expect(forecastText(family({ forecast: { left_accounts: 0, dry_at: Date.UTC(2026, 11, 9), shortfall_pct: 73.7, holds_with_banked: true, next_week_needed: null, next_week_have: null } }))).toMatch(/^About 0\.0 accounts of this week are left, the pool runs dry around .*, 73\.7% of an account short thanks to banked resets\.$/);
  });

  it("keeps the account rows of the meter tooltip", () => {
    const rows = accountTipRows([{ name: "Sam", rows: [{ l: "5h", p: 62, r: "2h" }, { l: "month", p: 102, r: "4d" }] }]);
    expect(rows.map((r) => [r.b, r.em, r.span])).toEqual([
      ["5h", "62% used", "resets in 2h"],
      ["billing month", "102% of plan used", "renews in 4d"],
    ]);
  });

  it("lists each model of the topics once and gives it a colour", () => {
    const topic = (name: string, models: string[] | null) => ({ name, pct: 1, eur: 1, warm_eur: 0, conversations: 1, models: models && models.map((model) => ({ model, pct: 1, eur: 1 })) });
    expect(topicModels([topic("a", ["sonnet"]), topic("b", null), topic("c", ["opus", "sonnet"])])).toEqual(["opus", "sonnet"]);
    expect(modelColors(["opus", "gpt-6.2-sol", "gpt-6.2-astra"])).toEqual({ opus: "var(--m-opus)", "gpt-6.2-sol": "var(--code-title)", "gpt-6.2-astra": "var(--code-keyword)" });
  });

  it("splits a day into its topics and what Nier does not hold", () => {
    const topics = [
      { name: "a", pct: 2, eur: 1 },
      { name: "b", pct: 6, eur: 2 },
    ];
    expect(daySlices({ ts: 5, pct: 10, eur: 4, topics })).toEqual([
      { name: "b", pct: 6, eur: 2, outside: false },
      { name: "a", pct: 2, eur: 1, outside: false },
      { name: "Outside Nier", pct: 2, eur: 1, outside: true },
    ]);
    expect(daySlices({ ts: 5, pct: 8, eur: 3, topics }).map((x) => x.name)).toEqual(["b", "a"]);
    expect(daySlices({ ts: 5, pct: null, eur: null, topics }).map((x) => x.name)).toEqual(["b", "a"]);
    expect(daySlices({ ts: 5, pct: 9, eur: 4, topics: [{ name: "a", pct: null, eur: null }] })).toEqual([{ name: "a", pct: null, eur: null, outside: false }]);
    expect(daySlices({ ts: 1, pct: 0, eur: 0, topics: [] })).toEqual([]);
  });
});
