import { describe, expect, it } from "vitest";
import { checkLine, claudeLine, planEngines, updateLine } from "./Settings";

const base = { enabled: true, current: "a", latest: "b", available: true, checked_with: "2.1.350", claude_newer: false };

describe("updateLine", () => {
  it("is empty without a state or while running or done", () => {
    expect(updateLine(base)).toBeNull();
    expect(updateLine({ ...base, state: { state: "running", build: "b", step: "x", at: 1 } })).toBeNull();
    expect(updateLine({ ...base, state: { state: "done", build: "b", step: "done", at: 1 } })).toBeNull();
  });

  it("names a failed or rolled back update with its error", () => {
    expect(updateLine({ ...base, state: { state: "failed", build: "b", step: "verify", error: "verify: bad sum", at: 1 } })).toBe("Update failed: verify: bad sum");
    expect(updateLine({ ...base, state: { state: "rolled_back", build: "b", step: "health", at: 1 } })).toBe("Update rolled back: health");
  });
});

describe("claudeLine", () => {
  it("is empty unless Claude Code is newer than the checked version", () => {
    expect(claudeLine(base)).toBeNull();
    expect(claudeLine({ ...base, claude_version: "2.2.0" })).toBeNull();
  });

  it("names both versions when Claude Code is newer", () => {
    expect(claudeLine({ ...base, claude_newer: true, claude_version: "2.2.0" })).toBe(
      "Claude Code 2.2.0 is newer than the version this Nier was checked with (2.1.350). Forms may look different until Nier updates.",
    );
  });
});

describe("checkLine", () => {
  it("says why the check for updates failed", () => {
    expect(checkLine(base)).toBeNull();
    expect(checkLine({ ...base, check_error: "404 Not Found" })).toBe("Could not check for updates: 404 Not Found");
  });
});

describe("planEngines", () => {
  const engine = (key: string, from: "sign_in" | "pool", kind: "read" | "api_key") => ({ key, label: key, from, left_pct: null, status: "unknown" as const, why: null, pool: null, none_available: false, out: [], accounts: [{ name: null, state: { kind }, windows: [], read_at: null }] });

  it("asks a price for the engines of a plan's sign-in only", () => {
    expect(planEngines({ engines: [engine("claude", "sign_in", "read"), engine("codex", "sign_in", "read")] })).toEqual(["claude", "codex"]);
    expect(planEngines({ engines: [engine("claude", "sign_in", "api_key"), engine("codex", "pool", "read"), engine("pi", "sign_in", "read")] })).toEqual([]);
  });
});
