import * as api from "../api/client";
import { t } from "../lang";
import { fail, toast } from "./slices/nav";
import { getState, set } from "./store";

export async function loadListeners(topic: number): Promise<void> {
  try {
    const list = await api.listListeners(topic);
    set((s) => ({ listeners: { ...s.listeners, [topic]: list } }));
  } catch (e) {
    toast(t("Could not read the listeners: {why}", { why: fail(e) }));
  }
}

/** A topic nobody has opened is read when it is opened. */
export function refreshListeners(topic: number) {
  if (getState().listeners[topic]) void loadListeners(topic);
}

/** A merge or its Undo moves listeners and only says "topics"; a topic that is gone is not asked for. */
export function reloadListeners() {
  const { listeners, topics } = getState();
  return Promise.all(topics.filter((t) => listeners[t.id]).map((t) => loadListeners(t.id)));
}

export const createListener = api.createListener;
export const updateListener = api.updateListener;
export const switchListener = api.switchListener;
export const checkListener = api.checkListener;
export const removeListener = api.removeListener;
export const listSignals = api.listSignals;
export const listenerSecret = api.listenerSecret;
export const newListenerSecret = api.newListenerSecret;
export const pasteListenerSecret = api.pasteListenerSecret;
export const getHookAddress = api.getHookAddress;
export const setHookAddress = api.setHookAddress;
export const removeHookAddress = api.removeHookAddress;
