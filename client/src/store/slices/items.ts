import { type Item, type ItemAnswerIn } from "../../api/types";
import { type Pick, closedLine, waitingToSend } from "../../logic/outbox";
import * as api from "../../api/client";
import { forPerson } from "../../logic/closed";
import { isForm, released } from "../../logic/formHold";
import { routeItem } from "../../logic/itemRef";
import { adminWordsOf, currentTopicId } from "../selectors";
import { getState, set } from "../store";
import { fail, localEvent, openThread, openWaitItem, toast } from "./nav";
import { showSide } from "./side";
import { type PlainKey, t, told } from "../../lang";
import { toldItem } from "../../logic/said";

export interface ItemsSlice {
  items: Item[];
  itemNote: Record<number, string>;
  sending: Record<number, true>;
  newItemId: number | null;
  openItemId: number | null;
  closedFocus: number | null;
  noteOpenId: number | null;
  viewScriptId: number | null;
  previews: Record<number, string>;
  obOpen: Record<number, boolean>;
  moreOpen: Record<string, boolean>;
  buttonNote: Record<number, string>;
}

export function itemsInitial(): ItemsSlice {
  return {
    items: [],
    itemNote: {},
    sending: {},
    newItemId: null,
    openItemId: null,
    closedFocus: null,
    noteOpenId: null,
    viewScriptId: null,
    previews: {},
    obOpen: {},
    moreOpen: {},
    buttonNote: {},
  };
}

export function applyItem(sent: Item) {
  const item = toldItem(sent);
  const s = getState();
  if (item.state === "dismissed") {
    set({ items: s.items.filter((i) => i.id !== item.id) });
    return;
  }
  const isCurrent = currentTopicId(s) === item.topic_id;
  const known = s.items.some((i) => i.id === item.id);
  if (item.closed && !item.closed.fail && item.kind === "script") set((st) => ({ items: st.items.filter((i) => !madeUpFor(i, item)) }));
  if (item.closed && !known) return;
  if (item.closed && isCurrent && !item.closed.fail) {
    set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
    addLocalFlow(item);
    return;
  }
  set((st) => ({ items: known ? st.items.map((i) => (i.id === item.id ? item : i)) : [item].concat(st.items) }));
  if (item.closed) addLocalFlow(item);
  if (!known && !item.closed && !item.run && !isCurrent && forPerson(item)) announceNew(item);
  if (item.closed && !item.closed.fail) {
    setTimeout(() => set((st) => ({ items: st.items.filter((i) => i.id !== item.id || !i.closed) })), 10000);
  }
}

/** A failed script of the conversation is made up for once a script asked after it ran. */
function madeUpFor(failed: Item, ran: Item): boolean {
  return failed.kind === "script" && !!failed.closed?.fail && failed.thread_id === ran.thread_id && failed.created <= ran.created;
}

function addLocalFlow(item: Item) {
  if (!item.closed || !["permission", "question", "script"].includes(item.kind)) return;
  const list = getState().events[item.thread_id];
  if (!list || list.some((e) => e.kind === "flow" && e.body.item_id === item.id)) return;
  if (currentTopicId(getState()) !== item.topic_id) return;
  localEvent(item.thread_id, "flow", { item_id: item.id, line: item.closed.line, state: "sent", fail: item.closed.fail, log: item.closed.log }, "system");
}

function announceNew(item: Item) {
  const s = getState();
  set({ newItemId: item.id });
  const topic = s.topics.find((t) => t.id === item.topic_id);
  if (window.matchMedia("(max-width:767px)").matches) toast(t("New to do in {name}", { name: topic?.name ?? t("another topic") }));
  setTimeout(() => {
    if (getState().newItemId === item.id) set({ newItemId: null });
  }, 7000);
}

export function setSending(ids: number[], on: boolean) {
  set((s) => {
    const sending = { ...s.sending };
    for (const id of ids) {
      if (on) sending[id] = true;
      else delete sending[id];
    }
    return { sending };
  });
}

const ENDED: Record<"question" | "request", Record<"dismissed" | "closed" | "gone", PlainKey>> = {
  question: { dismissed: "This question was already dismissed", closed: "This question was already answered", gone: "This question is no longer open" },
  request: { dismissed: "This request was already dismissed", closed: "This request was already answered", gone: "This request is no longer open" },
};

async function endedItemState(item: Item): Promise<string | undefined> {
  const ended = await api.closedItems(item.topic_id).catch(() => []);
  return ended.find((c) => c.id === item.id)?.state;
}

export async function commitAnswer(item: Item, pick: Pick, payload?: ItemAnswerIn): Promise<boolean> {
  const body: ItemAnswerIn = payload ?? (pick.ans ? { choice: pick.ans, note: pick.note || undefined } : { note: pick.note });
  setSending([item.id], true);
  try {
    applyItem(await api.answerItem(item.id, body));
  } catch (e) {
    if (e instanceof api.ApiError && e.status === 409) {
      const state = await endedItemState(item);
      set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
      const why = state === "dismissed" || state === "closed" ? state : "gone";
      toast(t(ENDED[item.kind === "question" ? "question" : "request"][why]));
    } else {
      toast(t("Answer not sent: {error}", { error: fail(e) }));
    }
    return false;
  } finally {
    setSending([item.id], false);
  }
  const after = getState().items.find((i) => i.id === item.id);
  if (!after || (after.closed && !after.closed.fail)) {
    set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
  }
  const closed = { line: closedLine(item, pick), fail: false, blocking: item.blocking, log: [] as string[] };
  if (currentTopicId(getState()) === item.topic_id && (item.kind === "permission" || item.kind === "question") && !(after && waitingToSend(after))) {
    const ev = getState().events[item.thread_id] ?? [];
    if (!ev.some((e) => e.kind === "flow" && e.body.item_id === item.id)) {
      localEvent(item.thread_id, "flow", { item_id: item.id, line: closed.line, state: "sent" }, "system");
    }
  }
  return true;
}

export async function runScript(item: Item) {
  if (item.run) return;
  set((s) => ({ openItemId: null, itemNote: { ...s.itemNote, [item.id]: "" } }));
  try {
    applyItem(await api.runItem(item.id));
  } catch (e) {
    const status = e instanceof api.ApiError ? e.status : 0;
    const note = status === 409 && item.sudo ? t(adminWordsOf(getState()).unavailable) : fail(e);
    set((s) => ({ itemNote: { ...s.itemNote, [item.id]: note } }));
  }
}

export async function runAgain(id: number) {
  try {
    applyItem(await api.runItem(id));
  } catch (e) {
    toast(t("Not run again: {error}", { error: fail(e) }));
  }
}

export function releaseHeldForms() {
  const s = getState();
  const open = new Set(s.items.filter(isForm).map((i) => i.id));
  const ids = released(s.formHold, s.typedAt, Date.now());
  const gone = Object.keys(s.formHold).map(Number).filter((id) => !open.has(id));
  const drop = new Set([...ids, ...gone]);
  if (!drop.size) return;
  set((st) => ({ formHold: Object.fromEntries(Object.entries(st.formHold).filter(([id]) => !drop.has(Number(id)))) }));
}

export function removeRow(id: number) {
  set((s) => ({ items: s.items.filter((i) => i.id !== id) }));
}

export function dismissItem(id: number) {
  set((s) => ({ items: s.items.filter((i) => i.id !== id) }));
  void api.dismissItem(id).catch(() => undefined);
}

function flashItem(id: number) {
  set({ newItemId: id });
  setTimeout(() => {
    if (getState().newItemId === id) set({ newItemId: null });
  }, 7000);
}

function revealRow(id: number) {
  requestAnimationFrame(() => document.querySelector(`.ri[data-id="${id}"]`)?.scrollIntoView({ block: "center" }));
}

function showClosedItem(id: number) {
  set({ closedFocus: id, modal: "closed", switcherNeeds: false, assignSlot: null, rewindPick: null });
  flashItem(id);
}

function showOpenItem(item: Item) {
  const route = routeItem(item, currentTopicId(getState()));
  if (route === "closed") return showClosedItem(item.id);
  if (route === "wait") return openWaitItem(item);
  if (route === "agent") {
    if (item.topic_id !== currentTopicId(getState())) void openThread(item.thread_id);
    showSide("agents");
    flashItem(item.id);
    revealRow(item.id);
    toast(t("Item #{id} is a task of the agent, under Tasks", { id: item.id }));
    return;
  }
  if (route === "later") {
    const wrap = document.getElementById("laterWrap");
    const chip = document.getElementById("laterChip");
    if (wrap && wrap.offsetParent !== null && chip?.getAttribute("aria-expanded") !== "true") chip?.click();
  }
  set({ view: "chat", modal: null, openItemId: item.id, railCur: item.id, ...(route === "rail" && { rail: true }) });
  flashItem(item.id);
  revealRow(item.id);
}

/** Opens the item a message names: its row in the right column when open, the Closed list when closed. */
export async function openItemRef(id: number) {
  const known = getState().items.find((i) => i.id === id);
  if (known) return showOpenItem(known);
  try {
    const open = (await api.listItems()).map(toldItem).find((i) => i.id === id);
    if (open) {
      set((s) => ({ items: [open].concat(s.items) }));
      return showOpenItem(open);
    }
    if ((await api.closedItems()).some((c) => c.id === id)) return showClosedItem(id);
  } catch (e) {
    toast(t("Could not look up item #{id}: {error}", { id, error: fail(e) }));
    return;
  }
  toast(t("Item #{id} not found", { id }));
}

export function toggleOpenItem(id: number) {
  set((s) => ({ openItemId: s.openItemId === id ? null : id, railCur: id }));
}

export function loadPreview(id: number) {
  if (getState().previews[id] !== undefined) return;
  api
    .previewItem(id)
    .then((p) => set((s) => ({ previews: { ...s.previews, [id]: told(p.said, p.summary) } })))
    .catch(() => undefined);
}
