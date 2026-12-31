import {
  type Activity,
  type EngineView,
  type WorkerState,
  type Item,
  type TaskLine,
  type SubAgent,
  type Thread,
  type Topic,
  type UsageView,
  type WorkerMeta,
  type DiskView,
  type ListenerView,
  type StreamMessage,
  type BootHealthOut,
} from "../../api/types";
import { accountsFromRows, routesFromRows } from "../../logic/accounts";
import { defaultThread, findThread, workerTurnUpdate } from "../../logic/threads";
import * as api from "../../api/client";
import { adaptEvent } from "../../api/adapt";
import { openStream } from "../../api/stream";
import { enginesMap } from "../../logic/engines";
import { listedTopics } from "../../logic/topics";
import { keepPending } from "../../logic/pending";
import { type Me, NOT_READ_ONLY, meChanged } from "../../logic/readonly";
import { rt } from "../runtime";
import { checkUpdate } from "../update";
import { reloadListeners, refreshListeners } from "../listeners";
import { getState, loadLocal, pruneLocal, saveLocal, set } from "../store";
import {
  applyEvent,
  fail,
  loadCommands,
  loadThread,
  markLive,
  openThread,
  patchDelivery,
  setLastLine,
  toast,
} from "./nav";
import { applySlots, loadSlots } from "./slots";
import { applyItem, releaseHeldForms } from "./items";
import { refreshRoadmap, scheduleRoadmap } from "./roadmap";
import { loadSent, scheduleSent, visited } from "./sent";
import { abandonSend } from "../unsent";
import { givesTextBack } from "../../logic/events";
import { drafts, returnedDraft } from "../../logic/drafts";
import { currentThread } from "../selectors";
import { loadUpdates } from "./updates";
import { t } from "../../lang";
import { toldItem } from "../../logic/said";

const RETURNED_KEEP_MS = 7 * 24 * 3600 * 1000;

export function editFailed(thread: number, eventId: number, opts?: { auto?: boolean }) {
  const list = getState().events[thread] ?? [];
  const ev = list.find((e) => e.id === eventId);
  if (!ev || ev.kind !== "user_text" || ev.from_app) return;
  abandonSend(eventId);
  const text = ev.body.text;
  const shell = !!ev.body.shell;
  set((s) => ({ events: { ...s.events, [thread]: (s.events[thread] ?? []).filter((e) => e.id !== eventId) }, shell }));
  if (opts?.auto) {
    const key = `nier.returned.${eventId}`;
    pruneLocal("nier.returned.", Date.now() - RETURNED_KEEP_MS);
    if (loadLocal(key) === null) {
      saveLocal(key, String(Date.now()));
      const back = returnedDraft(drafts.get(thread), text);
      if (currentThread(getState())?.thread.id === thread) window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: back }));
      else drafts.set(thread, back);
    }
  } else window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: text }));
  if (eventId > 0)
    api.withdrawMessage(thread, eventId).catch((e) => {
      if (opts?.auto && e instanceof api.ApiError && (e.status === 404 || e.status === 409)) return;
      toast(t("Could not withdraw: {error}", { error: fail(e) }));
    });
}

export interface StreamSlice {
  loaded: boolean;
  live: boolean;
  boot: BootHealthOut | null;
  loadError: string | null;
  usage: UsageView;
  workers: Record<number, WorkerState>;
  turn: Record<number, boolean>;
  bg: Record<number, number>;
  activity: Record<number, Activity | null>;
  subagents: Record<number, SubAgent[]>;
  tasks: Record<number, TaskLine[]>;
  engines: Record<string, EngineView>;
  readOnly: boolean;
  mirror: boolean;
  asOf: number | null;
  hostLabel: string | null;
  phone: boolean;
  phoneJoined: { name: string } | null;
  /** By topic, once read. */
  listeners: Record<number, ListenerView[]>;
  /** Goes up each time the server says the rules may have changed. */
  rulesRead: number;
  serverApi: number | null;
  disk: DiskView | null;
  updateBanner: boolean;
}

export function streamInitial(): StreamSlice {
  return {
    loaded: false,
    live: true,
    boot: null,
    loadError: null,
    usage: { engines: [] },
    workers: {},
    turn: {},
    bg: {},
    activity: {},
    subagents: {},
    tasks: {},
    engines: {},
    readOnly: false,
    mirror: false,
    asOf: null,
    hostLabel: null,
    phone: false,
    phoneJoined: null,
    listeners: {},
    rulesRead: 0,
    serverApi: null,
    disk: null,
    updateBanner: false,
  };
}

function applyMe(me: Me) {
  api.setReadOnly(me.read_only);
  document.body.classList.toggle("ro", me.read_only);
  set({ readOnly: me.read_only, mirror: me.mirror, asOf: me.as_of, hostLabel: me.host_label, phone: me.phone });
}

function showLive(live: boolean, boot?: BootHealthOut) {
  set({ live, boot: live ? null : (boot ?? null) });
}

function serverReady() {
  return new Promise<void>((resolve) => {
    rt.stream?.close();
    rt.stream = openStream(handleStream, (live, boot) => {
      showLive(live, boot);
      if (!live) return;
      rt.stream?.close();
      resolve();
    });
  });
}

async function loadMe() {
  try {
    applyMe(await api.getMe());
  } catch {
    const health = await api.health().catch(() => null);
    if (!health || !("step" in health)) return applyMe(NOT_READ_ONLY);
    showLive(false, health);
    await serverReady();
    await loadMe();
  }
}

async function pollMe() {
  const s = getState();
  if (!s.mirror) return;
  const before: Me = { read_only: s.readOnly, mirror: s.mirror, as_of: s.asOf, host_label: s.hostLabel, phone: s.phone };
  const me = await api.getMe().catch(() => NOT_READ_ONLY);
  applyMe(me);
  if (meChanged(before, me)) await refresh();
}

async function refreshTurn(thread: number) {
  try {
    const snap = await api.getWorkers();
    const w = snap[thread];
    set((s) => ({ turn: { ...s.turn, [thread]: !!w?.turn && thread !== s.current } }));
  } catch {
    return;
  }
}

export async function loadEngines() {
  try {
    set({ engines: enginesMap(await api.getEngines()) });
  } catch (e) {
    // Without an answer of the server the connection line already says why.
    if (e instanceof api.ApiError) toast(t("Engine features unknown: {error}", { error: fail(e) }));
  }
}

async function loadWorkers() {
  try {
    const snap = await api.getWorkers();
    const workers: Record<number, WorkerState> = {};
    const turn: Record<number, boolean> = {};
    const meta: Record<number, WorkerMeta> = {};
    const hold: Record<number, boolean> = {};
    const bg: Record<number, number> = {};
    for (const [id, w] of Object.entries(snap)) {
      workers[Number(id)] = w.state;
      turn[Number(id)] = w.turn && Number(id) !== getState().current;
      hold[Number(id)] = !!w.hold;
      bg[Number(id)] = w.bg;
      if (w.meta) meta[Number(id)] = w.meta;
    }
    set({ workers, turn, meta, hold, bg });
  } catch {
    return;
  }
}

/** The usage bar's figures; `off` when its option is unticked, which also leaves the Stats page. */
export async function loadUsage() {
  const usage = await api.getUsage();
  set((state) => ({ usage, view: usage.off && state.view === "stats" ? "chat" : state.view }));
}

async function load() {
  try {
    const topics = await api.listTopics();
    set({ topics });
    void loadUpdates();
    const items = await loadItems();
    set({ items });
    await loadWorkers();
    await loadSlots();
    api.getStats().then((stats) => set({ stats })).catch(() => undefined);
    const first = pickStart(topics, getState().slots);
    set({ loaded: true, loadError: null, rail: false });
    if (first !== null) await openThread(first, null, true);
  } catch (e) {
    set({ loaded: true, loadError: fail(e) });
  }
}

/** The first load again, for a window opened before the server answered. */
function reload() {
  rt.reload ??= api
    .getMe()
    .then(applyMe)
    .catch(() => undefined)
    .then(load)
    .finally(() => {
      rt.reload = null;
    });
}

export async function init() {
  clearInterval(rt.holdTimer);
  // Here, not in a view: a held form is shown and notified whatever screen is open.
  rt.holdTimer = setInterval(releaseHeldForms, 500);
  await loadMe();
  const pollUsage = () => {
    loadUsage().catch(() => undefined);
    api.getThreadAccounts().then((rows) => set({ threadAccounts: accountsFromRows(rows), threadRoutes: routesFromRows(rows) })).catch(() => undefined);
  };
  void pollUsage();
  clearInterval(rt.usageTimer);
  clearInterval(rt.meTimer);
  rt.usageTimer = setInterval(pollUsage, 60000);
  rt.meTimer = setInterval(() => void pollMe(), 60000);
  rt.enginesLoad = loadEngines();
  await load();
  rt.stream?.close();
  rt.stream = openStream(handleStream, (live, boot) => {
    const was = getState().live;
    showLive(live, boot);
    const failed = !!getState().loadError;
    if (live && failed) reload();
    else if (live && (!was || !rt.streamSeen)) void refresh();
    if (live && (!was || failed) && !Object.keys(getState().engines).length) rt.enginesLoad = loadEngines();
    if (live) {
      rt.streamSeen = true;
      rt.onLive?.();
    }
  });
}

function pickStart(topics: Topic[], slots: (number | null)[]): number | null {
  const saved = Number(loadLocal("nier-thread"));
  if (saved && findThread(topics, saved)) return saved;
  const shown = listedTopics(topics);
  const first = shown.find((t) => t.id === slots[0]) ?? shown.find((t) => t.state === "active") ?? shown[0];
  return first ? defaultThread(first, undefined) : null;
}

function applyTopics(topics: Topic[], requested: number, keep: boolean) {
  for (const [thread, o] of rt.engineOverrides) if (o.seq < requested) rt.engineOverrides.delete(thread);
  set((s) => {
    const base = keep ? keepPending(topics, s.topics) : topics;
    if (!rt.engineOverrides.size) return { topics: base };
    const over = (x: Thread) => {
      const o = rt.engineOverrides.get(x.id);
      return o ? { ...x, engine: o.engine } : x;
    };
    return { topics: base.map((t) => ({ ...t, threads: t.threads.map(over) })) };
  });
}

async function runRefresh() {
  const buf: StreamMessage[] = [];
  rt.refreshBuf = buf;
  set({ fetched: {} });
  try {
    const requested = ++rt.topicsSeq;
    applyTopics(await api.listTopics(), requested, true);
    void loadUpdates();
    set({ items: await loadItems() });
    await loadWorkers();
    await loadSlots();
    void loadSent();
    void reloadListeners();
    const cur = getState().current;
    if (cur !== null) await loadThread(cur, true);
    if (getState().view === "roadmap") void refreshRoadmap();
  } catch {
    return;
  } finally {
    rt.refreshBuf = null;
    for (const m of buf) handleStream(m);
  }
}

export async function refresh() {
  if (rt.creating > 0) {
    rt.refreshWanted = true;
    return;
  }
  while (rt.refreshing) await rt.refreshing;
  rt.refreshing = runRefresh();
  try {
    await rt.refreshing;
  } finally {
    rt.refreshing = null;
  }
}

export function stopStream() {
  clearInterval(rt.holdTimer);
  clearInterval(rt.usageTimer);
  clearInterval(rt.meTimer);
  rt.stream?.close();
  rt.stream = null;
}

function setSubagents(thread: number, agents: SubAgent[]) {
  set((s) => ({
    subagents: { ...s.subagents, [thread]: agents },
    bg: { ...s.bg, [thread]: agents.filter((a) => a.background && a.state === "running").length },
  }));
}

function applyWorker(data: Extract<StreamMessage, { type: "worker" }>["data"]) {
  const t = data.thread_id;
  const ended = getState().workers[t] === "working" && data.state !== "working";
  set((s) => ({
    workers: { ...s.workers, [t]: data.state },
    bg: data.state === "cold" || data.state === "dead" ? { ...s.bg, [t]: 0 } : s.bg,
    turn: workerTurnUpdate(s.workers[t], data.state, s.turn, t),
  }));
  if (ended) {
    if (t === getState().current && document.hasFocus() && !getState().readOnly) void api.markRead(t).catch(() => undefined);
    else void refreshTurn(t);
  }
  if (data.state === "warm" && data.thread_id === getState().current) loadCommands(data.thread_id);
}

export function handleStream(m: StreamMessage) {
  rt.refreshBuf?.push(m);
  switch (m.type) {
    case "event": {
      const ev = adaptEvent(m.data.event);
      if (ev) applyEvent(ev);
      break;
    }
    case "pending":
      scheduleSent();
      break;
    case "held":
      markLive("held", m.data.thread_id);
      set((s) => ({
        held: { ...s.held, [m.data.thread_id]: m.data.items },
        hold: m.data.items.length ? { ...s.hold, [m.data.thread_id]: true } : s.hold,
      }));
      break;
    case "delivery":
      patchDelivery(m.data.thread_id, m.data.event_id, m.data.state, m.data.error);
      if (m.data.state === "failed" && givesTextBack(m.data.error)) editFailed(m.data.thread_id, m.data.event_id, { auto: true });
      break;
    case "item":
      applyItem(m.data);
      scheduleRoadmap();
      scheduleSent();
      if (getState().updates.some((u) => u.state === "running")) void loadUpdates();
      break;
    case "button":
      set((s) => ({ buttonNote: { ...s.buttonNote, [m.data.thread_id]: m.data.text } }));
      setLastLine(m.data.thread_id, m.data.text);
      break;
    case "activity":
      set((s) => ({ activity: { ...s.activity, [m.data.thread_id]: m.data.running ? m.data : null } }));
      break;
    case "subagents":
      markLive("subagents", m.data.thread_id);
      setSubagents(m.data.thread_id, m.data.agents);
      break;
    case "worker_meta":
      set((s) => ({ meta: { ...s.meta, [m.data.thread_id]: m.data.meta } }));
      break;
    case "tasks":
      markLive("tasks", m.data.thread_id);
      set((s) => ({ tasks: { ...s.tasks, [m.data.thread_id]: m.data.tasks } }));
      break;
    case "snapshot":
      void pollMe();
      break;
    case "hello":
      set({ serverApi: m.data.api, disk: m.data.disk });
      void checkUpdate().catch((e) => console.warn("update check", e));
      break;
    case "disk": return set({ disk: m.data });
    case "slots":
      applySlots(m.data);
      break;
    case "lagged":
      void refresh();
      break;
    case "phone":
      set({ phoneJoined: { name: m.data.name } });
      toast(t("A phone was connected: {name}", { name: m.data.name }));
      break;
    case "visit":
      visited(m.data.thread_id, m.data.read_at);
      break;
    case "rules": return set((s) => ({ rulesRead: s.rulesRead + 1 }));
    case "listeners": return void refreshListeners(m.data.topic_id);
    case "topics":
      scheduleRoadmap();
      scheduleSent();
      void loadTopics().then(reloadListeners);
      break;
    case "worker":
      applyWorker(m.data);
      scheduleSent();
      break;
  }
}

export async function loadTopics() {
  void loadUpdates();
  try {
    const requested = ++rt.topicsSeq;
    applyTopics(await api.listTopics(), requested, false);
  } catch {
    return;
  }
}

async function loadItems(): Promise<Item[]> {
  try {
    return (await api.listItems()).map(toldItem);
  } catch {
    return getState().items;
  }
}
