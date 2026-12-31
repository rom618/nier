import { describe, expect, it } from "vitest";
import type { SubAgent } from "../api/types";
import { activeOf, agentReason, agentTimeTitle, buildTree, elapsedOf, findNode, runs } from "./agentTree";
import { use } from "../lang";
import fr from "../lang/fr";

const agent = (over: Partial<SubAgent>): SubAgent => ({
  id: "1-a", thread_id: 1, type: "Explore", desc: "a", prompt: "", model: "haiku", effort: "", depth: 1, state: "running", started: 0, ended: null, active_ms: 60_000, active_until: null, last_active: 0, turns: 1,
  tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: false, now: "", ...over,
});

describe("active time", () => {
  it("adds the time since the last line only while a running agent is mid-turn", () => {
    expect(activeOf(agent({ active_until: 100_000 }), 130_000)).toBe(90);
    expect(activeOf(agent({}), 130_000)).toBe(60);
    expect(activeOf(agent({ state: "done", active_until: 100_000 }), 130_000)).toBe(60);
    expect(elapsedOf(agent({ state: "done", ended: 120_000 }), 500_000)).toBe(120);
  });

  it("says in the tooltip when it started, how long it was active and elapsed, and its last activity", () => {
    const title = agentTimeTitle(agent({ turns: 3, last_active: 110_000 }), 130_000);
    expect(title.split("\n")).toEqual(["Started 2m 10s ago", "Active 1m 0s over 3 turns, elapsed 2m 10s", "Last activity 20s ago"]);
    expect(agentTimeTitle(agent({}), 130_000)).not.toContain("Last activity");
  });
});

describe("the tree of agents", () => {
  const ids = (nodes: ReturnType<typeof buildTree>) => nodes.map((n) => n.a.id);
  const done = (id: string, parent?: string) => agent({ id, parent, state: "done" });

  it("nests each agent under its caller, to any depth, and keeps an agent with an unknown caller at the top", () => {
    const roots = buildTree([done("p"), done("c", "p"), done("g", "c"), done("lost", "gone")]);
    expect(ids(roots)).toEqual(["p", "lost"]);
    expect(ids(roots[0].children)).toEqual(["c"]);
    expect(ids(findNode(roots, "c")!.children)).toEqual(["g"]);
    expect(findNode(roots, "nope")).toBeUndefined();
  });

  it("puts running children first and counts a finished caller as running while an agent below it runs", () => {
    const roots = buildTree([done("p"), done("a", "p"), done("b", "p"), agent({ id: "g", parent: "b" }), done("alone")]);
    expect(ids(roots[0].children)).toEqual(["b", "a"]);
    expect(roots.map(runs)).toEqual([true, false]);
  });

  it("adds the effort and the brief's first line to the tooltip", () => {
    const title = agentTimeTitle(agent({ effort: "medium", prompt: "Model choice: sonnet\nthen the rest" }), 1000);
    expect(title.split("\n").slice(-2)).toEqual(["Effort medium", "Model choice: sonnet"]);
  });
});

describe("why a sub-agent waits or failed", () => {
  it("is said in French with its figures, and stays the engine's words otherwise", () => {
    use("fr", fr);
    const said = ["waiting for memory: needs 0.5 GB, 0.3 GB free", "waiting for memory: needs 0.5 GB, this computer has 16 GB", "waiting: limit of 3 set by subagents.max", "its answer was cut", "resets 3pm"].map(agentReason);
    use("en");
    expect(said).toEqual([
      "attend de la mémoire\u00a0: il en faut 0,5\u00a0Go, 0,3\u00a0Go libres",
      "attend de la mémoire\u00a0: il en faut 0,5\u00a0Go, cet ordinateur en a 16\u00a0Go",
      "en attente\u00a0: limite de 3 fixée par subagents.max",
      "sa réponse a été coupée",
      "resets 3pm",
    ]);
    expect(agentReason("waiting for memory: needs 0.5 GB, 0.3 GB free")).toBe("waiting for memory: needs 0.5 GB, 0.3 GB free");
  });
});
