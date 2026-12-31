import type { FakeListener } from "../dev/fake-listeners";
import type { SignalRow } from "../src/api/types";

export const NOW = new Date(2030, 0, 2, 14, 40).getTime();

export const at = (hour: number, minute: number, daysAgo = 0) => new Date(2030, 0, 2 - daysAgo, hour, minute).getTime();

export function listener(id: number, name: string, patch: Partial<FakeListener> = {}): FakeListener {
  const source = patch.source ?? "webhook";
  const webhook = source === "webhook";
  return {
    id,
    name,
    topic_id: 1,
    thread_id: 1,
    source,
    target: webhook ? null : source === "file" ? "/home/sam/shop/import/prices.csv" : "curl -fsS https://status.example.com/api/payments",
    every_min: source === "command" ? 5 : null,
    effect: "prompt",
    effect_text: "Say what changed.",
    with_text: false,
    made_by: "person",
    agreed_at: at(9, 0, 3),
    created: at(9, 0, 3),
    hook_id: webhook ? `5f0c9a7be2d14c${30 + id}` : null,
    proof: webhook ? "given" : null,
    check: null,
    field: null,
    field_values: null,
    secret_set: false,
    status: "listening",
    fails: 0,
    lost: 0,
    waiting: 0,
    today: { signals: 0, prompts: 0, runs: 0 },
    ...patch,
  };
}

export const drawn = (): FakeListener[] => [
  listener(1, "Pipeline of main", { field: "status", field_values: ["failed", "passed"], today: { signals: 42, prompts: 17, runs: 0 }, last_signal: { ts: at(14, 2), summary: "status = failed" }, last_call: at(13, 12), last_call_note: "Signal received", proof_seen: "X-Hub-Signature-256" }),
  listener(2, "Review comments", { field: "action", field_values: ["created"], status: "on_hold", held_by: "agent", held_at: at(13, 40), waiting: 12, today: { signals: 15, prompts: 0, runs: 0 }, last_signal: { ts: at(14, 26), summary: "action = created" }, last_call: at(14, 26), last_call_note: "Signal received" }),
  listener(3, "New price list", { source: "file", status: "waiting", reason: "The agent is busy", waiting: 1, today: { signals: 3, prompts: 2, runs: 0 }, last_signal: { ts: at(14, 31), summary: "48 KB" } }),
  listener(4, "Shop deployed", { effect: "command", effect_text: "/home/sam/shop/tools/warm-cache.sh", last_signal: { ts: at(18, 40, 1), summary: "JSON, 3 KB" } }),
  listener(5, "Old catalogue", { source: "file", status: "off", off_by: "person", last_signal: { ts: at(9, 0, 21), summary: "51 KB" } }),
];

export const payments = (patch: Partial<FakeListener> = {}): FakeListener =>
  listener(6, "Payment page status", { source: "command", last_check: at(14, 37), last_good: at(14, 37), next_check: at(14, 43), today: { signals: 4, prompts: 3, runs: 0 }, last_signal: { ts: at(14, 2), summary: "answered" }, ...patch });

const row = (id: number, ts: number, summary: string, state: string, patch: Partial<SignalRow> = {}): SignalRow => ({ id, ts, summary, state, ...patch });

export const held: SignalRow[] = [
  ...Array.from({ length: 12 }, (_, i) => row(100 - i, at(14, 26 - i * 2), "action = created", "waiting")),
  row(80, at(13, 52), "action = created", "read", { acted_at: at(13, 55) }),
];

export const checked: SignalRow[] = [
  row(50, at(14, 2), "answered", "sent", { body: '{"payments":"ok"}', event_id: 1 }),
  row(49, at(11, 20), "answered", "sent", { body: '{"payments":"degraded"}', event_id: 2 }),
  row(48, at(11, 15), "answered", "sent", { body: '{"payments":"down"}', event_id: 2 }),
  row(47, at(9, 40), "answered", "sent", { body: '{"payments":"ok"}', event_id: 3 }),
  row(46, at(17, 48, 1), "answered", "sent", { body: '{"payments":"degraded"}', event_id: 4 }),
];
