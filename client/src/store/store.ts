import { useSyncExternalStore } from "react";
import { holdArrivals } from "../logic/formHold";
import { syncPicks } from "../logic/outbox";
import { rested } from "../logic/promptForm";
import { emptySlots, normalizePinned } from "../logic/slots";
import { deriveStates } from "../logic/threads";
import { NavSlice, navInitial } from "./slices/nav";
import { SettingsSlice, settingsInitial } from "./slices/settings";
import { StatsSlice, statsInitial } from "./slices/stats";
import { SideSlice, sideInitial } from "./slices/side";
import { SlotsSlice, slotsInitial } from "./slices/slots";
import { ItemsSlice, itemsInitial } from "./slices/items";
import { RoadmapSlice, roadmapInitial } from "./slices/roadmap";
import { StreamSlice, streamInitial } from "./slices/stream";
import { PicksSlice, picksInitial } from "./slices/picks";
import { SentSlice, sentInitial } from "./slices/sent";
import { SendSlice, sendInitial } from "./slices/send";
import { PromptSlice, promptInitial } from "./slices/prompt";
import { TopicsSlice, topicsInitial } from "./slices/topics";
import { PickTargetSlice, pickTargetInitial } from "./slices/pickTarget";
import { WalkSlice, walkInitial } from "./slices/walk";
import { UpdatesSlice, updatesInitial } from "./slices/updates";

export type { Modal, ToastAction, ReaderState } from "./slices/nav";
export { initialReader } from "./slices/nav";
export type { ThemeChoice } from "./slices/settings";
export type { PickTarget } from "./slices/pickTarget";
export type { MoveSheet, SplitSheet } from "./slices/topics";
export type { SideTab } from "../logic/sideView";

export type State = NavSlice & WalkSlice & PickTargetSlice & TopicsSlice & PromptSlice & SendSlice & PicksSlice & StreamSlice & ItemsSlice & RoadmapSlice & SentSlice & SlotsSlice & SideSlice & StatsSlice & SettingsSlice & UpdatesSlice;

function buildInitial(): State {
  return {
    ...navInitial(),
    ...settingsInitial(),
    ...statsInitial(),
    ...sideInitial(),
    ...slotsInitial(),
    ...itemsInitial(),
    ...roadmapInitial(),
    ...streamInitial(),
    ...picksInitial(),
    ...sentInitial(),
    ...sendInitial(),
    ...promptInitial(),
    ...topicsInitial(),
    ...pickTargetInitial(),
    ...walkInitial(),
    ...updatesInitial(),
  };
}

let initialState: State | null = null;

function initial(): State {
  return (initialState ??= buildInitial());
}

let state: State | null = null;
const listeners = new Set<() => void>();

export function getState(): State {
  return (state ??= initial());
}

export function set(patch: Partial<State> | ((s: State) => Partial<State>)) {
  const before = getState();
  let next = before;
  const p = typeof patch === "function" ? patch(next) : patch;
  next = { ...next, ...p };
  // Every way into the items passes here, so a form that arrives while the person types is always held.
  if ("items" in p) next = { ...next, picks: syncPicks(next.items, next.picks), formHold: holdArrivals(before.items, next.items, next.typedAt, next.formHold, Date.now()), forms: rested(next.forms, next.items) };
  if ("topics" in p || "items" in p || "workers" in p || "turn" in p || "bg" in p) {
    const topics = deriveStates(next.topics, next.items, next.workers, next.turn, next.bg);
    if (topics !== next.topics) next = { ...next, topics };
  }
  state = next;
  listeners.forEach((l) => l());
}

export function resetStore() {
  state = { ...initial(), slots: emptySlots(), pinned: normalizePinned([]) };
  listeners.forEach((l) => l());
}

export function subscribe(l: () => void) {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function useStore<T>(selector: (s: State) => T): T {
  const read = () => selector(getState());
  return useSyncExternalStore(subscribe, read, read);
}

export function saveLocal(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    return;
  }
}

export function pruneLocal(prefix: string, olderThan: number) {
  const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i) ?? "");
  for (const k of keys) if (k.startsWith(prefix) && Number(localStorage.getItem(k)) < olderThan) localStorage.removeItem(k);
}

export function loadLastThreads(): Record<number, number> {
  try {
    const v = JSON.parse(loadLocal("nier-last-thread") ?? "{}") as Record<string, unknown>;
    const out: Record<number, number> = {};
    for (const [k, t] of Object.entries(v)) if (typeof t === "number") out[Number(k)] = t;
    return out;
  } catch {
    return {};
  }
}

export function loadLocal(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
