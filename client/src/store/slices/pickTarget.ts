import { type Item, type Topic } from "../../api/types";
import { clearPick, setPick } from "../../logic/outbox";
import * as api from "../../api/client";
import { routeAnswer } from "../../logic/route";
import { currentThread } from "../selectors";
import { getState, set } from "../store";
import { fail, toast } from "./nav";
import { applyItem } from "./items";
import { resultToast } from "./picks";
import { t } from "../../lang";

export interface PickTargetSlice {
  pickTarget: PickTarget | null;
}

export function pickTargetInitial(): PickTargetSlice {
  return {
    pickTarget: null,
  };
}

export type PickTarget = { thread: number } | { route: number; text?: string };

export function startMove() {
  const cur = currentThread(getState());
  if (!cur) return;
  set({ pickTarget: { thread: cur.thread.id }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export function cancelPick() {
  set({ pickTarget: null, modal: null });
}

export function startRoutePick(item: Item, text?: string) {
  set({ pickTarget: { route: item.id, text }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export async function sendRoute(item: Item, topicId?: number, text?: string) {
  set((s) => ({ picks: setPick(s.picks, item.id, { ans: "send", label: t("Send"), note: "", pending: true }), pickTarget: null, modal: s.pickTarget ? null : s.modal }));
  try {
    const done = await api.answerItem(item.id, routeAnswer(topicId, text));
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(t("Not sent: {error}", { error: fail(e) }));
  }
}

export async function chooseMoveTarget(topic: Topic) {
  const pt = getState().pickTarget;
  if (!pt) return;
  if ("route" in pt) {
    const item = getState().items.find((i) => i.id === pt.route);
    if (item) await sendRoute(item, topic.id, pt.text);
    else set({ pickTarget: null, modal: null });
    return;
  }
  try {
    const out = await api.moveThread(pt.thread, topic.id, true);
    set({ move: { thread: pt.thread, topicId: topic.id, topicName: topic.name, out }, pickTarget: null, modal: "move" });
  } catch (e) {
    set({ pickTarget: null, modal: null });
    toast(t("Cannot move: {error}", { error: fail(e) }));
  }
}
