import { describe, expect, it } from "vitest";
import type { ReaderRepo } from "../api/types";
import { askDraft, commitAge, hasHeading, normalizePath, parseDocPage, refreshNote, resolveLink, shortTag } from "./reader";

const repos: ReaderRepo[] = [
  { name: "catalog", available: true, kind: "packages" },
  { name: "notes", available: true, kind: "docs" },
];

describe("resolveLink", () => {
  it("resolves a sibling page", () => {
    expect(resolveLink("topics/a/index.md", "other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
    expect(resolveLink("topics/a/index.md", "./other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
  });
  it("resolves parent folders", () => {
    expect(resolveLink("topics/a/index.md", "../b.md")).toEqual({ kind: "page", path: "topics/b.md" });
    expect(resolveLink("topics/a/index.md", "../../machines/kiosk.md")).toEqual({ kind: "page", path: "machines/kiosk.md" });
  });
  it("resolves from a page at the repo root", () => {
    expect(resolveLink("README.md", "guides/coding.md")).toEqual({ kind: "page", path: "guides/coding.md" });
  });
  it("resolves from a package overview to its pages", () => {
    expect(resolveLink("servers/package.yaml", "skills/ssh/SKILL.md")).toEqual({ kind: "page", path: "servers/skills/ssh/SKILL.md" });
    expect(resolveLink("servers/package.yaml", "../house-rules/instructions.md")).toEqual({ kind: "page", path: "house-rules/instructions.md" });
  });
  it("drops the fragment and the query", () => {
    expect(resolveLink("topics/a.md", "b.md#section")).toEqual({ kind: "page", path: "topics/b.md" });
    expect(resolveLink("topics/a.md", "b.md?x=1")).toEqual({ kind: "page", path: "topics/b.md" });
  });
  it("refuses a link leaving the repo", () => {
    expect(resolveLink("topics/a.md", "../../x.md")).toBeNull();
    expect(resolveLink("a.md", "../x.md")).toBeNull();
  });
  it("refuses absolute paths, other schemes, hidden parts and non-markdown", () => {
    expect(resolveLink("topics/a.md", "/etc/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "file:///x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "javascript:alert(1)")).toBeNull();
    expect(resolveLink("topics/a.md", ".git/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "b.txt")).toBeNull();
    expect(resolveLink("topics/a.md", "dir/")).toBeNull();
    expect(resolveLink("topics/a.md", "%2e%2e/%2e%2e/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "#top")).toBeNull();
    expect(resolveLink("topics/a.md", "")).toBeNull();
  });
  it("keeps web links as external", () => {
    expect(resolveLink("topics/a.md", "https://example.com/x.md")).toEqual({ kind: "external", href: "https://example.com/x.md" });
    expect(resolveLink("topics/a.md", "mailto:a@b.c")).toEqual({ kind: "external", href: "mailto:a@b.c" });
  });
});

describe("normalizePath", () => {
  it("collapses dots and refuses to climb out", () => {
    expect(normalizePath("a/./b//c/../d.md")).toBe("a/b/d.md");
    expect(normalizePath("../a.md")).toBeNull();
    expect(normalizePath("")).toBeNull();
  });
});

describe("parseDocPage", () => {
  it("splits the repo name from the path", () => {
    expect(parseDocPage("notes/topics/web-shop/index.md", repos)).toEqual({ repo: "notes", path: "topics/web-shop/index.md" });
    expect(parseDocPage("catalog/house-rules/instructions.md", repos)).toEqual({ repo: "catalog", path: "house-rules/instructions.md" });
  });
  it("refuses repos the reader does not have and odd paths", () => {
    expect(parseDocPage("infra/topics/a.md", repos)).toBeNull();
    expect(parseDocPage("notes/topics/a.md", [])).toBeNull();
    expect(parseDocPage("notes/topics/../a.md", repos)).toBeNull();
    expect(parseDocPage("notes/topics/a.txt", repos)).toBeNull();
    expect(parseDocPage("topics", repos)).toBeNull();
  });
});

describe("refreshNote", () => {
  it("says a packages repo was only re-read", () => {
    expect(refreshNote("packages", { ok: true, outcome: "packages are read from disk on every request; nothing to pull" })).toBe("Reloaded");
  });
  it("words the git outcome of a docs repo", () => {
    expect(refreshNote("docs", { ok: true, outcome: "Already up to date." })).toBe("Already up to date");
    expect(refreshNote("docs", { ok: true, outcome: "Fast-forward\n a.md | 2 +-" })).toBe("Updated");
    expect(refreshNote("docs", { ok: false, outcome: "fatal: not a git repository" })).toBe("Could not update: fatal: not a git repository");
  });
});

describe("shortTag and hasHeading", () => {
  it("keeps the first part of a long audience", () => {
    expect(shortTag("everyone")).toBe("everyone");
    expect(shortTag("everyone ; a Codex account in the shared pool")).toBe("everyone");
    expect(shortTag("technical team and server maintainers, and anyone who has a request")).toBe("technical team and server maintainers,…");
  });
  it("finds a top heading anywhere but not a sub-heading", () => {
    expect(hasHeading("\n# SSH\ntext")).toBe(true);
    expect(hasHeading("## Rules\ntext")).toBe(false);
    expect(hasHeading("- Who it is for: everyone\n")).toBe(false);
  });
});

describe("askDraft and commitAge", () => {
  it("names the repo and the file", () => {
    expect(askDraft("notes", "topics/ci.md")).toBe("Please change `notes/topics/ci.md`: ");
  });
  it("words an age", () => {
    const now = 10_000_000_000;
    expect(commitAge(now - 30_000, now)).toBe("1 min ago");
    expect(commitAge(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(commitAge(now - 3 * 3600_000, now)).toBe("3h 00m ago");
    expect(commitAge(now - 72 * 3600_000, now)).toBe("3d 0h 00m ago");
  });
});
