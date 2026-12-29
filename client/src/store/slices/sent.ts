import * as api from "../../api/client";
import type { Dispatch } from "../../api/types";
import { set } from "../store";

const QUIET_MS = 300;
let pending: ReturnType<typeof setTimeout> | null = null;

export interface SentSlice {
  sent: Dispatch[];
}

export function sentInitial(): SentSlice {
  return { sent: [] };
}

export async function loadSent() {
  try {
    set({ sent: await api.listSent() });
  } catch {
    return;
  }
}

export function scheduleSent() {
  if (pending !== null) return;
  pending = setTimeout(() => {
    pending = null;
    void loadSent();
  }, QUIET_MS);
}

export function visited(thread: number, at: number) {
  set((s) => ({ topics: s.topics.map((t) => (t.threads.some((x) => x.id === thread) ? { ...t, threads: t.threads.map((x) => (x.id === thread ? { ...x, read_at: at } : x)) } : t)) }));
  scheduleSent();
}
