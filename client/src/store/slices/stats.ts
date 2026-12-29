import { type StatsView } from "../../api/types";
import * as api from "../../api/client";
import { set } from "../store";

export interface StatsSlice {
  stats: StatsView | null;
  statsKey: string | null;
  sortTab: "proposals" | "applied";
}

export function statsInitial(): StatsSlice {
  return {
    stats: null,
    statsKey: null,
    sortTab: "proposals",
  };
}

export function refreshStats() {
  api.getStats().then((stats) => set({ stats })).catch(() => undefined);
}

export function showStats(on: boolean, statsKey: string | null = null) {
  set({ view: on ? "stats" : "chat", statsKey });
  if (on) refreshStats();
}

export function showSort() {
  set({ view: "sort", modal: null, sortTab: "proposals" });
}

export function showApplied() {
  set({ view: "sort", modal: null, sortTab: "applied" });
}
