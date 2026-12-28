import { describe, expect, it } from "vitest";
import type { EngineUsage, PoolFamily, UsageView } from "../api/types";
import { accountRows, poolFamilies, relative } from "./left";

const engine = (over: Partial<EngineUsage>): EngineUsage => ({ key: "claude", label: "Claude", from: "proxy", left_pct: null, status: "unknown", why: null, accounts: [], pool: null, ...over });

describe("usage answer", () => {
  it("says the time until a reset", () => {
    expect(relative(-5)).toBe("0m");
    expect(relative(90 * 60_000)).toBe("1h 30m");
    expect(relative((3 * 1440 + 5 * 60) * 60_000)).toBe("3d 5h");
  });

  it("gives the header one row per window, with the reset counted from now", () => {
    const usage: UsageView = {
      engines: [engine({ accounts: [{ name: "Nova", state: { kind: "read" }, read_at: 0, windows: [{ key: "5h", used_pct: 62, resets_at: 1000 + 130 * 60_000 }, { key: "7d", used_pct: 41, resets_at: null }] }] })],
    };
    expect(accountRows(usage, 1000)).toEqual([{ name: "Nova", rows: [{ l: "5h", p: 62, r: "2h 10m" }, { l: "7d", p: 41, r: "" }] }]);
    expect(poolFamilies(usage)).toEqual([]);
  });

  it("gives no figure to a sign-in's window that has reset since the reading, and says so", () => {
    const now = 10_000_000;
    const windows = [{ key: "5h", used_pct: 95, resets_at: now - 1 }, { key: "7d", used_pct: 41, resets_at: now + 60_000 }];
    const usage: UsageView = { engines: [engine({ from: "sign_in", accounts: [{ name: null, state: { kind: "read" }, read_at: now - 16 * 60_000, windows }] })] };
    const [row] = accountRows(usage, now);
    expect(row.name).toBe("Claude");
    expect(row.rows).toEqual([{ l: "7d", p: 41, r: "1m" }]);
    expect(row.notes).toHaveLength(2);
    expect(row.notes![0]).toMatch(/^5h reset at .+, not read since$/);
    expect(row.notes![1]).toMatch(/^read at .+/);
  });

  it("says why a sign-in or a silent usage service has no figure", () => {
    const why = "signed out: run `claude auth login`";
    const signedOut = engine({ from: "sign_in", why, accounts: [{ name: null, state: { kind: "signed_out", how: "claude auth login" }, read_at: null, windows: [] }] });
    const failed = engine({ why: "could not be read: timeout", accounts: [{ name: null, state: { kind: "failed", message: "timeout" }, read_at: null, windows: [] }] });
    expect(accountRows({ engines: [signedOut, failed] }, 0)).toEqual([
      { name: "Claude", rows: [], notes: [why] },
      { name: "Claude", rows: [], notes: ["could not be read: timeout"] },
    ]);
  });

  it("takes the pool families from the engines that have one, in the server's order", () => {
    const family = (name: string) => ({ name }) as PoolFamily;
    const usage: UsageView = { engines: [engine({ pool: family("claude") }), engine({ key: "codex", pool: family("codex") })] };
    expect(poolFamilies(usage).map((f) => f.name)).toEqual(["claude", "codex"]);
    expect(accountRows(usage, 0)).toEqual([]);
    expect(poolFamilies({ engines: [] })).toEqual([]);
  });
});
