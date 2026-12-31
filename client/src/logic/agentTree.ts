import type { SubAgent } from "../api/types";
import { fmtS, num } from "./format";
import { known, t, tn } from "../lang";

/** Why a sub-agent waits or failed: the sentences with values are read back from the server's English. */
export function agentReason(reason: string): string {
  const figure = (x: string) => num(Number(x), x.includes(".") ? 1 : 0);
  const memory = /^waiting for memory: needs ([\d.]+) GB, (?:([\d.]+) GB free|this computer has ([\d.]+) GB)$/.exec(reason);
  if (memory?.[2]) return t("waiting for memory: needs {needs} GB, {free} GB free", { needs: figure(memory[1]), free: figure(memory[2]) });
  if (memory) return t("waiting for memory: needs {needs} GB, this computer has {total} GB", { needs: figure(memory[1]), total: figure(memory[3]) });
  const limit = /^waiting: limit of (\d+) set by (\S+)$/.exec(reason);
  return limit ? t("waiting: limit of {max} set by {name}", { max: limit[1], name: limit[2] }) : known(reason);
}

export function elapsedOf(a: SubAgent, now: number): number {
  return ((a.ended ?? now) - a.started) / 1000;
}

export function activeOf(a: SubAgent, now: number): number {
  const open = a.state === "running" && a.active_until != null ? Math.max(0, now - a.active_until) : 0;
  return (a.active_ms + open) / 1000;
}

export function answeredBy(a: SubAgent): string | null {
  return a.answered_by && !a.answered_by.includes(a.model) ? a.answered_by : null;
}

export function agentTimeTitle(a: SubAgent, now: number): string {
  return [
    t("Started {time} ago", { time: fmtS((now - a.started) / 1000) }),
    tn(a.turns, "Active {active} over {n} turn, elapsed {elapsed}", "Active {active} over {n} turns, elapsed {elapsed}", { active: fmtS(activeOf(a, now)), elapsed: fmtS(elapsedOf(a, now)) }),
    ...(a.last_active ? [t("Last activity {time} ago", { time: fmtS((now - a.last_active) / 1000) })] : []),
    ...(a.effort ? [t("Effort {effort}", { effort: a.effort })] : []),
    ...(a.prompt ? [a.prompt.split("\n")[0].slice(0, 160)] : []),
  ].join("\n");
}

export interface AgentNode {
  a: SubAgent;
  children: AgentNode[];
}

export function runs(node: AgentNode): boolean {
  return node.a.state === "running" || node.a.state === "queued" || node.children.some(runs);
}

export function buildTree(agents: SubAgent[]): AgentNode[] {
  const nodes = new Map(agents.map((a) => [a.id, { a, children: [] as AgentNode[] }]));
  const roots: AgentNode[] = [];
  for (const node of nodes.values()) {
    const parent = node.a.parent ? nodes.get(node.a.parent) : undefined;
    (parent ? parent.children : roots).push(node);
  }
  for (const node of nodes.values()) node.children.sort((x, y) => Number(runs(y)) - Number(runs(x)));
  return roots;
}

export function findNode(nodes: AgentNode[], id: string): AgentNode | undefined {
  for (const node of nodes) {
    const found = node.a.id === id ? node : findNode(node.children, id);
    if (found) return found;
  }
  return undefined;
}
