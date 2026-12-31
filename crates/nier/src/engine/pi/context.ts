import { spawn } from "node:child_process";
import { realpathSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";

type Usage = { tokens: number | null; contextWindow: number; percent: number | null };
type Context = { cwd?: string; getContextUsage?: () => Usage | undefined };
type Tool = { name: string; sourceInfo: { source: string } };
type ToolCall = { toolName: string; input: { path?: unknown } };
type Pi = { on(event: string, handler: (event: unknown, ctx: Context) => unknown): void; getAllTools?: () => Tool[] };

const EVENTS = ["session_start", "message_end", "turn_end", "model_select", "session_compact"];
const READ_TOOLS = ["read", "grep", "find", "ls"];

/** Where `path` really is, when that is inside one of `folders`; a path that names nothing is not. */
function inside(path: string, cwd: string, folders: string[]): string | undefined {
  try {
    const real = realpathSync(resolve(cwd, path));
    const holds = (folder: string) => {
      const rest = relative(realpathSync(folder), real);
      return rest !== ".." && !rest.startsWith(`..${sep}`) && !isAbsolute(rest);
    };
    return folders.some(holds) ? real : undefined;
  } catch {
    return undefined;
  }
}

/** A reading sub-agent: pi's own four reading tools, inside its folders only. */
function confine(pi: Pi, folders: string[]) {
  pi.on("tool_call", (event, ctx) => {
    const { toolName, input } = event as ToolCall;
    const own = pi.getAllTools?.().some((tool) => tool.name === toolName && tool.sourceInfo.source === "builtin");
    if (!own || !READ_TOOLS.includes(toolName)) return { block: true, reason: "not a reading tool of this sub-agent" };
    const path = input.path ?? ".";
    const real = typeof path === "string" && ctx.cwd ? inside(path, ctx.cwd, folders) : undefined;
    if (!real) return { block: true, reason: "outside this sub-agent's folders" };
    // The tool is given the path that was checked: it cannot read the same words as another place.
    input.path = real;
    return undefined;
  });
}

/** Hands Nier the context figure pi computes for its own footer, through `nier hook context`. */
export default function nierContext(pi: Pi, run: typeof spawn = spawn) {
  const roots = process.env.NIER_READ_ROOTS;
  if (roots) confine(pi, JSON.parse(roots) as string[]);
  const nier = process.env.NIER_EXE;
  if (!nier) return;
  let sent = "";
  let waiting = "";
  let busy = false;
  const send = () => {
    if (busy || !waiting || waiting === sent) return;
    busy = true;
    sent = waiting;
    const child = run(nier, ["hook", "context"], { stdio: ["pipe", "ignore", "ignore"] });
    let over = false;
    const done = (taken: boolean) => {
      if (over) return;
      over = true;
      busy = false;
      if (taken) return send();
      sent = "";
    };
    child.on("error", () => done(false));
    child.on("close", (code) => done(code === 0));
    child.stdin?.on("error", () => {});
    child.stdin?.end(sent);
  };
  const read = (_event: unknown, ctx: Context) => {
    const usage = ctx.getContextUsage?.();
    if (!usage) return;
    waiting = JSON.stringify({ tokens: usage.tokens, window: usage.contextWindow, percent: usage.percent });
    send();
  };
  for (const event of EVENTS) pi.on(event, read);
}
