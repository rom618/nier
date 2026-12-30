import { describe, expect, it } from "vitest";
import type { AccountUsage, EngineUsage, OutAccount, PoolFamily, UsageView } from "../api/types";
import { accountNotes, currentEngine, figure, fiveHoursLeft, noAccountLine, offCount, outWords, ownEngines, poolFamilies, relative, servingAccount, shownEngines, tone, when } from "./left";

const engine = (over: Partial<EngineUsage>): EngineUsage => ({ key: "claude", label: "Claude", from: "proxy", left_pct: null, status: "unknown", why: null, accounts: [], pool: null, none_available: false, out: [], ...over });

const account = (name: string | null, over: Partial<AccountUsage> = {}): AccountUsage => ({ name, state: { kind: "read" }, read_at: 0, windows: [], ...over });

const window = (key: string, used_pct: number, resets_at: number | null) => ({ key, used_pct, resets_at });

describe("usage header", () => {
  it("says the time until a reset", () => {
    expect(relative(-5)).toBe("0m");
    expect(relative(90 * 60_000)).toBe("1h 30m");
    expect(relative((3 * 1440 + 5 * 60) * 60_000)).toBe("3d 5h");
  });

  it("says one figure of what is left per engine, else words, never 0 or 100 without a reading", () => {
    expect(figure(engine({ left_pct: 310.4 }))).toBe("310% left");
    const only = (state: AccountUsage["state"]) => figure(engine({ accounts: [account(null, { state })] }));
    expect([{ kind: "waiting" as const }, { kind: "signed_out" as const, how: "x" }, { kind: "api_key" as const }, { kind: "not_given" as const }, { kind: "failed" as const, message: "m" }, { kind: "read" as const }].map(only)).toEqual(["not read yet", "signed out", "API key", "no limits given", "unknown", "not read yet"]);
    expect(figure(engine({ none_available: true, left_pct: 40 }))).toBe("no account");
    const gone = (from: EngineUsage["from"], names: (string | null)[]) => figure(engine({ from, none_available: true, accounts: names.map((n) => account(n, { state: { kind: "signed_out", how: "x" } })) }));
    expect([gone("proxy", ["Nova"]), gone("proxy", ["Nova", "Vega"]), gone("proxy", [])]).toEqual(["no account", "no account", "no account"]);
    expect([tone(engine({ status: "green" })), tone(engine({ status: "amber" })), tone(engine({ status: "red" })), tone(engine({ status: "unknown", none_available: true }))]).toEqual(["", "amber", "red", "red"]);
  });

  it("gives room to the engines with a figure and to the conversation's one", () => {
    const claude = engine({ left_pct: 62 });
    const codex = engine({ key: "codex", label: "OpenAI" });
    const gemini = engine({ key: "antigravity", label: "Gemini" });
    const usage: UsageView = { engines: [claude, codex, gemini] };
    expect(currentEngine(usage, "codex", null)).toBe(codex);
    expect(currentEngine(usage, "pi", "ccflare-claude-code")).toBe(claude);
    expect(currentEngine(usage, "pi", null)).toBeUndefined();
    expect(currentEngine(usage, null, null)).toBe(claude);
    expect(shownEngines(usage.engines, "codex")).toEqual([claude, codex]);
    expect(shownEngines([codex, gemini], undefined)).toEqual([codex]);
    expect(shownEngines([], undefined)).toEqual([]);
    const gone = engine({ key: "codex", none_available: true });
    expect(shownEngines([claude, gone], "claude")).toEqual([claude, gone]);
    expect(shownEngines([claude, { ...gone, from: "sign_in" }], "claude")).toEqual([claude]);
  });

  it("gives what is left of the 5 hours: the serving account's, else the most any usable account has", () => {
    const five = (name: string, used: number, resets: number | null = 200) => account(name, { windows: [window("5h", used, resets), window("7d", 60, null)] });
    const two = engine({ accounts: [five("Nova", 92), five("Vega", 34.6)] });
    expect([fiveHoursLeft(two, "Nova", 100), fiveHoursLeft(two, null, 100)]).toEqual([8, 65]);
    expect(fiveHoursLeft(engine({ accounts: [five("Nova", 104)] }), null, 100)).toBe(0);
    expect(fiveHoursLeft(engine({ accounts: two.accounts, out: [{ name: "Vega", reason: { kind: "not_serving" }, until: null }] }), null, 100)).toBe(8);
    expect(fiveHoursLeft(engine({ accounts: two.accounts, none_available: true }), null, 100)).toBeNull();
    expect([fiveHoursLeft(two, null, 300), fiveHoursLeft(engine({ accounts: [account("Lyra", { windows: [window("7d", 0, null)] })] }), null, 100)]).toEqual([null, null]);
  });

  it("takes the one account, or the one that served the conversation", () => {
    const two = engine({ accounts: [account("Nova"), account("Vega")] });
    expect(servingAccount(two, "Vega")?.name).toBe("Vega");
    expect(servingAccount(two, null)).toBeUndefined();
    expect(servingAccount(engine({ accounts: [account(null)] }), "Vega")?.name).toBeNull();
    expect(servingAccount(undefined, "Vega")).toBeUndefined();
  });

  it("says who cannot serve and why, only with what the service said", () => {
    const at = new Date(2030, 0, 2, 14, 20).getTime();
    const now = new Date(2030, 0, 2, 9, 0).getTime();
    const out = [
      { name: "Nova", reason: { kind: "signed_out" as const, how: "claude auth login" }, until: null },
      { name: "Vega", reason: { kind: "limit" as const, window: "5h" }, until: at },
      { name: "Lyra", reason: { kind: "not_serving" as const }, until: null },
    ];
    const clock = when(at, now);
    expect(outWords(out[1], now)).toBe(`5-hour limit reached, resets ${clock}`);
    expect(outWords(out[0], now)).toBe("signed out: run `claude auth login`");
    expect(noAccountLine(engine({ none_available: true, out }), now)).toBe(`No Claude account is available: Nova is signed out, Vega resets at ${clock}, Lyra is not serving`);
    expect(noAccountLine(engine({ none_available: true, why: "no account on the usage service: add one there or sign one in" }), now)).toBe("No Claude account is available: no account on the usage service: add one there or sign one in");
    expect(noAccountLine(engine({ out }), now)).toBeNull();
    expect([offCount(engine({ out })), offCount(engine({ out, none_available: true }))]).toEqual([3, 0]);
  });

  it("names the engine itself when its plain sign-in cannot serve, not an account", () => {
    const at = new Date(2030, 0, 2, 14, 20).getTime();
    const now = new Date(2030, 0, 2, 9, 0).getTime();
    const only = (from: EngineUsage["from"], reason: OutAccount["reason"], until: number | null) => engine({ from, none_available: true, accounts: [account(null)], out: [{ name: null, reason, until }] });
    const signedOut = only("sign_in", { kind: "signed_out", how: "claude auth login" }, null);
    const limit = only("sign_in", { kind: "limit", window: "5h" }, at);
    expect([figure(signedOut), figure(limit)]).toEqual(["signed out", "limit reached"]);
    expect(noAccountLine(signedOut, now)).toBe("Claude is signed out: run `claude auth login`");
    expect(noAccountLine(limit, now)).toBe(`Claude's limit is reached, it resets at ${when(at, now)}`);
    expect(noAccountLine(only("sign_in", { kind: "limit", window: "7d" }, null), now)).toBe("Claude's limit is reached");
    expect([figure(only("proxy", { kind: "limit", window: "7d" }, at)), figure(only("proxy", { kind: "limit", window: "5h" }, at)), figure(only("proxy", { kind: "not_serving" }, null))]).toEqual(["0% left", "limit reached", "no account"]);
  });

  it("gives an account its reason, or the age of a sign-in's reading", () => {
    const now = 10_000_000;
    const a = account(null, { read_at: now - 16 * 60_000, windows: [window("5h", 95, now - 1), window("7d", 41, now + 60_000)] });
    const notes = accountNotes(engine({ from: "sign_in", accounts: [a] }), a, now);
    expect(notes).toHaveLength(2);
    expect(notes[0]).toMatch(/^5 h reset at .+, not read since$/);
    expect(notes[1]).toMatch(/^read at .+/);
    expect(accountNotes(engine({ accounts: [a] }), a, now)).toEqual([]);
    const failed = account("Nova", { state: { kind: "failed", message: "timeout\nmore" } });
    expect(accountNotes(engine({ accounts: [failed] }), failed, now)).toEqual(["could not be read: timeout"]);
  });

  it("keeps the pool's engines apart from the ones the header counts itself", () => {
    const family = (name: string) => ({ name }) as PoolFamily;
    const own = engine({ key: "antigravity" });
    const usage: UsageView = { engines: [engine({ pool: family("claude") }), engine({ key: "codex", pool: family("codex") }), own] };
    expect(poolFamilies(usage).map((f) => f.name)).toEqual(["claude", "codex"]);
    expect(ownEngines(usage)).toEqual([own]);
    expect(servingAccount(usage.engines[0], null)).toBeUndefined();
  });
});
