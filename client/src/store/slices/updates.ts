import * as api from "../../api/client";
import type { UpdateChange, UpdateChoice, UpdatePrompt, UpdateRow, UpdateUndo } from "../../api/types";
import { set } from "../store";
import { fail, toast } from "./nav";

export interface UpdatesSlice {
  updates: UpdatePrompt[];
}

export function updatesInitial(): UpdatesSlice {
  return { updates: [] };
}

export async function loadUpdates() {
  try {
    set({ updates: await api.listUpdates() });
  } catch {
    return;
  }
}

export async function updateRows(id: string): Promise<UpdateRow[]> {
  try {
    return await api.updateRows(id);
  } catch (e) {
    toast(fail(e));
    return [];
  }
}

export async function updateChanges(id: string): Promise<UpdateChange[]> {
  try {
    return await api.updateChanges(id);
  } catch (e) {
    toast(fail(e));
    return [];
  }
}

export async function answerUpdate(id: string, choice: UpdateChoice, words: string | null) {
  try {
    const view = await api.answerUpdate(id, choice, words);
    set((s) => ({ updates: s.updates.map((u) => (u.id === id ? view : u)) }));
  } catch (e) {
    toast(fail(e));
    await loadUpdates();
  }
}

export async function undoUpdate(id: string, dryRun: boolean): Promise<UpdateUndo | null> {
  try {
    const out = await api.undoUpdate(id, dryRun);
    if (!dryRun) await loadUpdates();
    return out;
  } catch (e) {
    toast(fail(e));
    return null;
  }
}
