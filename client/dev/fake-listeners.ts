import type { HookAddressOut, ListenerIn, ListenerView, SignalRow } from "../src/api/types";

export type FakeListener = ListenerView & { topic_id: number };

const fresh = () => ({
  list: [] as FakeListener[],
  signals: {} as Record<number, SignalRow[]>,
  hook: { url: null, port: 7343, app_port: 7340, status: "closed", error: null } as HookAddressOut,
  sent: [] as ListenerIn[],
  pasted: {} as Record<number, string>,
  secretNo: {} as Record<number, number>,
});

export const fakeListeners = fresh();

export function resetListeners() {
  Object.assign(fakeListeners, fresh());
}

export function setListeners(b: { list?: FakeListener[]; signals?: Record<number, SignalRow[]>; hook?: HookAddressOut }) {
  Object.assign(fakeListeners, b);
}

function view(id: number, thread: number, topic: number, b: ListenerIn, was?: FakeListener): FakeListener {
  const webhook = b.source === "webhook";
  const proof = webhook ? (b.proof ?? "given") : null;
  const hook = webhook ? (was?.hook_id ?? `5f0c9a7be2d14c${String(id).padStart(2, "0")}`) : null;
  const path = hook && proof !== "address" ? `/hook/${hook}` : null;
  return {
    agreed_at: Date.now(),
    created: was?.created ?? Date.now(),
    fails: 0,
    lost: 0,
    made_by: "person",
    waiting: 0,
    today: { signals: 0, prompts: 0, runs: 0 },
    secret_set: false,
    status: proof === "pasted" && !was?.secret_set ? "needs_secret" : "listening",
    ...was,
    ...b,
    id,
    thread_id: thread,
    topic_id: topic,
    proof,
    hook_id: hook,
    check: b.check ?? null,
    local_url: path && `http://127.0.0.1:7340${path}`,
    outside_url: null,
  };
}

function refused(b: ListenerIn): string | null {
  if (!b.name.trim()) return "name: is empty";
  if (b.source === "file" && !b.target?.startsWith("/")) return "target: give the whole path of the file";
  if (b.source !== "webhook" && !b.target?.trim()) return "target: is empty";
  if (b.field && !b.field_values) return "field_values: give the values, none empty";
  if (!b.effect_text.trim()) return "effect_text: is empty";
  return null;
}

function secretOf(l: FakeListener) {
  const base = fakeListeners.hook.url ?? "http://127.0.0.1:7340";
  const n = fakeListeners.secretNo[l.id] ?? 1;
  const address = `${base}/hook/${l.hook_id}`;
  if (l.proof === "address") return { address: `${address}/${n}c0ffee00c0ffee00c0ffee00c0ffee0`, secret: null };
  return { address, secret: l.proof === "given" ? `example-secret-${n}-not-a-real-one` : null };
}

export interface ListenerAnswer {
  code: number;
  data?: unknown;
  /** The topic whose windows must read again. */
  topic?: number;
}

const missing: ListenerAnswer = { code: 404, data: { error: "not found" } };

function one(method: string, l: FakeListener, rest: string, b: Record<string, unknown>, before: number | null): ListenerAnswer {
  const changed = (patch: Partial<FakeListener>): ListenerAnswer => {
    Object.assign(l, patch);
    return { code: 200, data: l, topic: l.topic_id };
  };
  if (rest === "" && method === "PUT") {
    const input = b as unknown as ListenerIn;
    const why = refused(input);
    if (why) return { code: 400, data: { error: why } };
    fakeListeners.sent.push(input);
    return changed(view(l.id, l.thread_id, l.topic_id, input, l));
  }
  if (rest === "" && method === "DELETE") {
    fakeListeners.list = fakeListeners.list.filter((x) => x.id !== l.id);
    return { code: 204, topic: l.topic_id };
  }
  if (rest === "state") {
    if (b.to === "off") return changed({ off_by: "person", status: "off" });
    if (b.to === "hold") return changed({ off_by: null, held_by: "person", held_at: Date.now(), status: "on_hold" });
    return changed({ off_by: null, held_by: null, held_at: null, status: "listening" });
  }
  if (rest === "check") return changed({ last_check: Date.now(), last_good: Date.now(), fails: 0, last_error: null, status: "listening" });
  if (rest === "signals") {
    const rows = (fakeListeners.signals[l.id] ?? []).filter((r) => before === null || r.id < before);
    return { code: 200, data: { signals: rows.slice(0, 50) } };
  }
  if (rest === "secret" && method === "GET") return { code: 200, data: secretOf(l) };
  if (rest === "secret" && method === "POST") {
    fakeListeners.secretNo[l.id] = (fakeListeners.secretNo[l.id] ?? 1) + 1;
    return { code: 200, data: secretOf(l), topic: l.topic_id };
  }
  if (rest === "secret" && method === "PUT") {
    const secret = String(b.secret ?? "").trim();
    if (!secret) return { code: 400, data: { error: "secret: a text of 1 to 4096 characters" } };
    fakeListeners.pasted[l.id] = secret;
    return changed({ secret_set: true, status: "listening" });
  }
  return missing;
}

function hookAddress(method: string, b: Record<string, unknown>): ListenerAnswer {
  if (method === "PUT") {
    const url = String(b.url ?? "").trim();
    if (!url.startsWith("https://")) return { code: 400, data: { error: "url: an https:// address without user, query or fragment" } };
    fakeListeners.hook = { ...fakeListeners.hook, url, status: "open", error: null };
  }
  if (method === "DELETE") {
    fakeListeners.hook = { ...fakeListeners.hook, url: null, status: "closed", error: null };
    return { code: 204 };
  }
  return { code: 200, data: fakeListeners.hook };
}

export function listenersRoute(method: string, url: URL, b: Record<string, unknown>, topicOf: (thread: number) => number | undefined): ListenerAnswer | null {
  const path = url.pathname;
  if (path === "/api/hook-address") return hookAddress(method, b);
  let r = /^\/api\/topics\/(\d+)\/listeners$/.exec(path);
  if (r) return { code: 200, data: { listeners: fakeListeners.list.filter((l) => l.topic_id === Number(r![1])) } };
  r = /^\/api\/threads\/(\d+)\/listeners$/.exec(path);
  if (r && method === "POST") {
    const input = b as unknown as ListenerIn;
    const why = refused(input);
    if (why) return { code: 400, data: { error: why } };
    const topic = topicOf(Number(r[1]));
    if (topic === undefined) return missing;
    fakeListeners.sent.push(input);
    const made = view(fakeListeners.list.reduce((top, l) => Math.max(top, l.id), 0) + 1, Number(r[1]), topic, input);
    fakeListeners.list.push(made);
    return { code: 200, data: made, topic };
  }
  r = /^\/api\/listeners\/(\d+)(?:\/(state|check|signals|secret))?$/.exec(path);
  if (!r) return null;
  const l = fakeListeners.list.find((x) => x.id === Number(r![1]));
  const before = url.searchParams.get("before");
  return l ? one(method, l, r[2] ?? "", b, before === null ? null : Number(before)) : missing;
}
