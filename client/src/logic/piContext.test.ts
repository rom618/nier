import { EventEmitter } from "node:events";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import nierContext from "../../../crates/nier/src/engine/pi/context";

type Usage = { tokens: number | null; contextWindow: number; percent: number | null };
type Sent = { command: string; args: string[]; message: string; finish: (code: number) => void };

const usage = (tokens: number | null, percent: number | null): Usage => ({ tokens, contextWindow: 272_000, percent });

function load(run?: Parameters<typeof nierContext>[1]) {
  const sent: Sent[] = [];
  const handlers = new Map<string, (event: unknown, ctx: { getContextUsage?: () => Usage | undefined }) => void>();
  const fake = ((command: string, args: string[]) => {
    const child = Object.assign(new EventEmitter(), {
      stdin: Object.assign(new EventEmitter(), { end: (message: string) => sent.push({ command, args, message, finish: (code) => child.emit("close", code) }) }),
    });
    return child;
  }) as unknown as NonNullable<Parameters<typeof nierContext>[1]>;
  nierContext({ on: (event, handler) => handlers.set(event, handler) }, run ?? fake);
  const fire = (now: Usage | undefined, event = "turn_end") => handlers.get(event)!({}, { getContextUsage: () => now });
  return { sent, handlers, fire };
}

describe("the pi extension that hands Nier the context figure of pi", () => {
  beforeEach(() => vi.stubEnv("NIER_EXE", "/opt/nier/bin/nier"));
  afterEach(() => vi.unstubAllEnvs());

  it("reads it at the start, after each answer and turn, at a model change and after a summary", () => {
    const { handlers, fire, sent } = load();
    expect([...handlers.keys()].sort()).toEqual(["message_end", "model_select", "session_compact", "session_start", "turn_end"]);
    fire(usage(255_616, 93.97), "message_end");
    expect(sent.map((s) => [s.command, s.args])).toEqual([["/opt/nier/bin/nier", ["hook", "context"]]]);
    expect(JSON.parse(sent[0].message)).toEqual({ tokens: 255_616, window: 272_000, percent: 93.97 });
  });

  it("keeps the nulls pi gives after a summary", () => {
    const { fire, sent } = load();
    fire(usage(null, null), "session_compact");
    expect(JSON.parse(sent[0].message)).toEqual({ tokens: null, window: 272_000, percent: null });
  });

  it("sends the same value once", () => {
    const { fire, sent } = load();
    fire(usage(10, 1), "message_end");
    sent[0].finish(0);
    fire(usage(10, 1));
    expect(sent).toHaveLength(1);
  });

  it("sends one at a time and keeps only the newest value that waits", () => {
    const { fire, sent } = load();
    fire(usage(10, 1));
    fire(usage(20, 2));
    fire(usage(30, 3));
    expect(sent).toHaveLength(1);
    sent[0].finish(0);
    expect(sent.map((s) => JSON.parse(s.message).tokens)).toEqual([10, 30]);
    sent[1].finish(0);
    expect(sent).toHaveLength(2);
  });

  it("sends the value again at the next event when Nier did not take it", () => {
    const { fire, sent } = load();
    fire(usage(10, 1));
    sent[0].finish(1);
    expect(sent).toHaveLength(1);
    fire(usage(10, 1));
    expect(sent).toHaveLength(2);
  });

  it("sends nothing without a model, from a pi without the figure, or outside Nier", () => {
    const { fire, sent, handlers } = load();
    fire(undefined);
    handlers.get("turn_end")!({}, {});
    expect(sent).toHaveLength(0);
    vi.stubEnv("NIER_EXE", "");
    expect(load().handlers.size).toBe(0);
  });

  it("does not throw when the nier program is missing, and tries again later", async () => {
    vi.stubEnv("NIER_EXE", "/nier-test-no-such-program");
    const { spawn } = await import("node:child_process");
    const children: Promise<unknown>[] = [];
    const real = ((...args: Parameters<typeof spawn>) => {
      const child = spawn(...args);
      children.push(new Promise((over) => child.on("close", over)));
      return child;
    }) as typeof spawn;
    const { fire } = load(real);
    expect(() => fire(usage(10, 1))).not.toThrow();
    await children[0];
    fire(usage(10, 1));
    expect(children).toHaveLength(2);
    await children[1];
  });
});
