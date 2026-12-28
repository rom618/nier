import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { SubAgent } from "../api/types";
import { AgentEntry } from "./AgentRows";

const shell = (state: string) => ({ id: "1-sh-a", kind: "shell", desc: "sleep 2; exit 7", state, started: 0, ended: 2000 }) as SubAgent;

const row = (state: string) => renderToStaticMarkup(createElement(AgentEntry, { node: { a: shell(state), children: [] }, now: 5000 }));

describe("a background command in the task panel", () => {
  it("shows a failure as one", () => {
    expect(row("failed")).toContain("\u2715");
    expect(row("failed")).toContain("failed, 2s");
  });

  it("shows a stopped one with a neutral mark and the word", () => {
    expect(row("stopped")).toContain("halt");
    expect(row("stopped")).toContain("stopped, 2s");
    expect(row("stopped")).not.toContain("\u2715");
  });

  it("keeps the check mark for one that is done", () => {
    expect(row("done")).toContain("\u2713");
    expect(row("done")).toContain("done, 2s");
  });
});

const agent = (state: string) => ({ id: "1-a", kind: "agent", desc: "Fix the parser", state, model: "haiku", started: 0, ended: 2000, active_ms: 2000, active_until: null, last_active: 0, turns: 1, tokens: 0, effort: "", prompt: "" }) as unknown as SubAgent;

const agentRow = (state: string) => renderToStaticMarkup(createElement(AgentEntry, { node: { a: agent(state), children: [] }, now: 5000 }));

describe("an agent in the task panel", () => {
  it("says in words that it failed or was stopped", () => {
    expect(agentRow("failed")).toContain("failed \u00b7 haiku");
    expect(agentRow("stopped")).toContain("stopped \u00b7 haiku");
    expect(agentRow("stopped")).toContain("halt");
  });

  it("adds no word to one that is done", () => {
    expect(agentRow("done")).not.toContain("done \u00b7");
  });
});
