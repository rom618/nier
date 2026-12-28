import { spawn } from "node:child_process";

type Usage = { tokens: number | null; contextWindow: number; percent: number | null };
type Context = { getContextUsage?: () => Usage | undefined };
type Pi = { on(event: string, handler: (event: unknown, ctx: Context) => void): void };

const EVENTS = ["session_start", "message_end", "turn_end", "model_select", "session_compact"];

/** Hands Nier the context figure pi computes for its own footer, through `nier hook context`. */
export default function nierContext(pi: Pi, run: typeof spawn = spawn) {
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
