import { type Item } from "../../api/types";
import { type Picks, type Pick, clearPick, planSendBlocking, rowChoices, setPick } from "../../logic/outbox";
import { findThread } from "../../logic/threads";
import { routeAnswer } from "../../logic/route";
import * as api from "../../api/client";
import { getState, set } from "../store";
import { fail, openThread, openTopic, toast } from "./nav";
import { applyItem, commitAnswer } from "./items";
import { refresh } from "./stream";
import { t, told } from "../../lang";

export interface PicksSlice {
  picks: Picks;
}

export function picksInitial(): PicksSlice {
  return {
    picks: {},
  };
}

export function resultToast(item: Item) {
  const r = item.result;
  if (!r || item.closed?.fail) return;
  const name = r.name ?? "";
  const text = item.what === "note" ? t("Note kept for {name}", { name }) : item.kind === "route" ? t("Sent to {name}", { name }) : r.created ? t("Created {name}", { name }) : told(r.said, r.summary);
  const thread = r.thread_id ?? null;
  const topic = r.topic_id ?? null;
  void refresh();
  const open = async () => {
    if (thread !== null) {
      if (!findThread(getState().topics, thread)) await refresh();
      await openThread(thread);
    } else if (topic !== null) {
      if (!getState().topics.some((t) => t.id === topic)) await refresh();
      openTopic(topic);
    }
  };
  toast(text, thread !== null || topic !== null ? { label: t("Open"), run: () => void open() } : undefined);
}

export async function pickItem(item: Item, choiceIndex: number, note: string) {
  const c = rowChoices(item)[choiceIndex];
  if (!c) return;
  const pick = { ans: c.ans, label: c.label, note, pending: true };
  set((s) => ({ picks: setPick(s.picks, item.id, pick), openItemId: null, noteOpenId: null }));
  if (item.blocking) return;
  try {
    const done = await api.answerItem(item.id, { choice: c.ans, note: note || undefined });
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(t("Answer not saved: {error}", { error: fail(e) }));
  }
}

/** Sends each card as it stands, oldest first; one that fails stays open and its reason is returned. */
export async function sendAll(cards: { item: Item; text?: string }[]): Promise<Record<number, string>> {
  set((s) => ({ picks: cards.reduce((p, c) => setPick(p, c.item.id, { ans: "send", label: t("Send"), note: "", pending: true }), s.picks) }));
  const failed: Record<number, string> = {};
  const sent: string[] = [];
  const noted: string[] = [];
  for (const { item, text } of [...cards].sort((a, b) => a.item.id - b.item.id)) {
    try {
      const done = await api.answerItem(item.id, routeAnswer(undefined, text));
      applyItem(done);
      (item.what === "note" ? noted : sent).push(done.result?.name ?? "");
    } catch (e) {
      set((s) => ({ picks: clearPick(s.picks, item.id) }));
      failed[item.id] = fail(e);
    }
  }
  if (sent.length || noted.length) {
    void refresh();
    toast([sent.length ? t("Sent to {name}", { name: sent.join(", ") }) : "", noted.length ? t("Note kept for {name}", { name: noted.join(", ") }) : ""].filter(Boolean).join(". "));
  }
  return failed;
}

export async function unpick(id: number) {
  const item = getState().items.find((i) => i.id === id);
  set((s) => ({ picks: clearPick(s.picks, id) }));
  if (item && item.state === "selected") {
    try {
      applyItem(await api.undoItem(id));
    } catch (e) {
      toast(t("Could not undo: {error}", { error: fail(e) }));
    }
  }
}

export async function commitPicks(sends: { item: Item; pick: Pick }[]) {
  for (const { item, pick } of sends) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    await commitAnswer(item, pick);
  }
}

export async function sendTopic(topic: number) {
  const s = getState();
  await commitPicks(planSendBlocking(s.items, s.picks, topic));
}

export async function sendQueued(topic: number) {
  try {
    await api.sendTopicItems(topic);
  } catch (e) {
    toast(t("Could not send: {error}", { error: fail(e) }));
  }
}
