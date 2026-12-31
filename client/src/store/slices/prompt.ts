import { type Item } from "../../api/types";
import {
  type FormSend,
  type FormState,
  CHAT_TEXT,
  afterSend,
  choicesOf,
  clampIdx,
  clearAnswer,
  cursorOf,
  expandForms,
  firstGap,
  formSends,
  go,
  goTo,
  isAnswered,
  isLone,
  noteOf,
  planSend,
  moveCursor,
  moveReview,
  reviewCursor,
  payloadFor,
  readyAnswers,
  refuseIndex,
  select,
  sendsAlone,
  setCursor,
  wantsFree,
  typeFree,
  typeOther,
} from "../../logic/promptForm";
import { blockersOf, formPlaced } from "../selectors";
import { getState } from "../store";
import { formOf, setForm } from "./nav";
import { commitAnswer, dismissItem, setSending } from "./items";
import { type PlainKey, t } from "../../lang";

export interface PromptSlice {
  forms: Record<number, FormState>;
}

export function promptInitial(): PromptSlice {
  return {
    forms: {},
  };
}

function promptCtx() {
  const s = getState();
  const th = s.current;
  if (th === null) return null;
  const list = blockersOf(s, th);
  const form = formPlaced(s, th);
  return { th, list, form, item: list[form.idx] as Item | undefined };
}

const NEED_TEXT: PlainKey = "Type your answer first, or pick an option";

function advanceForm(th: number, list: Item[], next: FormState) {
  const item = list[next.idx];
  if (item && !isAnswered(item, next) && wantsFree(item, next)) {
    setForm(th, next, t(NEED_TEXT));
    return;
  }
  if (item?.form && sendsAlone(item) && !noteOf(list, next)) {
    setForm(th, next);
    void sendForm(th, item.form.parent);
    return;
  }
  if (isLone(list) && item && isAnswered(item, next)) {
    setForm(th, next);
    void sendAnswers();
    return;
  }
  if (isLone(list)) {
    setForm(th, next);
    return;
  }
  setForm(th, go(next, list.length, 1));
}

export function promptGo(delta: number) {
  const c = promptCtx();
  if (c && !isLone(c.list)) setForm(c.th, go(c.form, c.list.length, delta));
}

export function promptCommentEnter() {
  const c = promptCtx();
  if (!c) return;
  if (!isLone(c.list)) {
    promptGo(1);
    return;
  }
  if (c.item && isAnswered(c.item, c.form)) void sendAnswers();
  else setForm(c.th, c.form, t("Pick an option first"));
}

export function promptTab(idx: number) {
  const c = promptCtx();
  if (c) setForm(c.th, goTo(c.form, c.list.length, idx));
}

export function promptSelect(i: number) {
  const c = promptCtx();
  if (!c?.item || i >= choicesOf(c.item).length) return;
  if (choicesOf(c.item)[i].next) {
    advanceForm(c.th, c.list, c.form);
    return;
  }
  setForm(c.th, select(c.form, c.list, i));
}

export function promptConfirm() {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { th, list, form, item } = c;
  const cs = choicesOf(item);
  const i = cursorOf(form, item);
  if (i >= cs.length) {
    void promptChat(item);
    return;
  }
  const text = !!(form.answers[item.id]?.free ?? "").trim();
  if (item.form?.multi) {
    if (cs[i].next) advanceForm(th, list, form);
    else setForm(th, select(form, list, i));
    return;
  }
  const next = select(form, list, i);
  if (cs[i].free && !text) setForm(th, next);
  else advanceForm(th, list, next);
}

export function promptPick(i: number) {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { th, list, form, item } = c;
  if (choicesOf(item)[i]?.next) {
    advanceForm(th, list, form);
    return;
  }
  const next = select(form, list, i);
  if (choicesOf(item)[i]?.free || item.form?.multi) setForm(th, next);
  else advanceForm(th, list, next);
}

export function promptCursor(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.th, moveCursor(c.form, c.list, dir));
}

export function promptFree(itemId: number, text: string) {
  const c = promptCtx();
  if (c) setForm(c.th, typeFree(c.form, c.list, itemId, text));
}

export function promptNote(text: string) {
  const c = promptCtx();
  if (c) setForm(c.th, { ...c.form, note: text, rcur: undefined });
}

export function promptNoteEnter() {
  const c = promptCtx();
  if (!c) return;
  setForm(c.th, { ...c.form, rcur: undefined });
  promptSubmit();
}

export function promptTypeOther(ch: string) {
  const c = promptCtx();
  if (c) setForm(c.th, typeOther(c.form, c.list, ch));
}

export function promptFreeConfirm() {
  const c = promptCtx();
  if (!c?.item) return;
  if (!(c.form.answers[c.item.id]?.free ?? "").trim()) {
    setForm(c.th, c.form, t(NEED_TEXT));
    return;
  }
  advanceForm(c.th, c.list, c.form);
}

export function promptLeaveField(up: boolean, down = false) {
  const c = promptCtx();
  document.getElementById("prompt")?.focus();
  if (!c?.item || !(up || down)) return;
  const other = choicesOf(c.item).findIndex((x) => x.free);
  if (up && other > 0) setForm(c.th, setCursor(c.form, c.item, other - 1));
  if (down && other >= 0) setForm(c.th, moveCursor(c.form, c.list, 1));
}

export function promptReviewMove(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.th, moveReview(c.form, c.list.length, dir));
}

export function promptReviewEnter() {
  const c = promptCtx();
  if (!c) return;
  const at = reviewCursor(c.form, c.list.length);
  if (at < c.list.length) promptTab(at);
  else if (at === c.list.length) promptSubmit();
  else denyPrompt(true);
}

export function promptSubmit() {
  const c = promptCtx();
  if (!c) return;
  const { th, list, form } = c;
  const gap = firstGap(list, form);
  if (gap === null) {
    void sendAnswers();
    return;
  }
  setForm(th, goTo(form, list.length, gap), t("Answer this question first"));
}

export function promptClamp() {
  const c = promptCtx();
  if (!c) return;
  const f = clampIdx(c.form, isLone(c.list) ? 0 : c.list.length);
  if (f !== c.form) setForm(c.th, f);
}

export async function sendAnswers() {
  const s = getState();
  const th = s.current;
  if (th === null) return;
  const list = blockersOf(s, th);
  const form = formOf(th);
  const { forms, ready, carrier } = planSend(list, form);
  if (!ready.length && !forms.length) return;
  const next = afterSend(form, [...ready.map((r) => r.item.id), ...forms.flatMap((f) => f.ids)]);
  setForm(th, carrier === undefined ? next : { ...next, note: undefined });
  const ids = [...forms.map((f) => f.parent), ...ready.map((r) => r.item.id)];
  const giveNoteBack = () => setForm(th, { ...formOf(th), note: formOf(th).note || form.note });
  setSending(ids, true);
  try {
    for (const f of forms) {
      if (await commitForm(f)) continue;
      giveAnswersBack(th, form, f.ids);
      if (f.parent === carrier) giveNoteBack();
    }
    for (const r of ready) {
      const sent = await commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.choice.free ? r.text : r.comment }, payloadFor(r.item, r));
      if (sent) continue;
      giveAnswersBack(th, form, [r.item.id]);
      if (r.item.id === carrier) giveNoteBack();
    }
  } finally {
    setSending(ids, false);
  }
}

/** The answers of a send that failed go back into their form, as they were typed. */
function giveAnswersBack(th: number, sent: FormState, ids: number[]) {
  const form = formOf(th);
  const back = Object.fromEntries(ids.filter((id) => sent.answers[id]).map((id) => [id, sent.answers[id]]));
  setForm(th, { ...form, answers: { ...back, ...form.answers } });
}

async function sendForm(th: number, parentId: number) {
  const form = formOf(th);
  const f = formSends(blockersOf(getState(), th), form).find((x) => x.parent === parentId);
  if (!f) return;
  setForm(th, afterSend(form, f.ids));
  if (!(await commitForm(f))) giveAnswersBack(th, form, f.ids);
}

async function commitForm(f: FormSend): Promise<boolean> {
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return false;
  const label = [...Object.values(f.answers), ...(f.note ? [f.note] : [])].join(" / ");
  return commitAnswer(parent, { ans: "", label, note: "" }, { answers: f.answers, note: f.note });
}

export async function promptChat(item: Item) {
  const f = item.form;
  if (!f) return;
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return;
  const th = getState().current;
  const ids = expandForms([parent]).map((p) => p.id);
  const form = th === null ? null : formOf(th);
  if (th !== null && form) setForm(th, afterSend(form, ids));
  const sent = await commitAnswer(parent, { ans: "", label: t("Chat about this"), note: "" }, { note: CHAT_TEXT });
  if (!sent && th !== null && form) giveAnswersBack(th, form, ids);
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function denyPrompt(refuse = false) {
  const s = getState();
  const th = s.current;
  if (th === null) return;
  const list = blockersOf(s, th);
  const form = formPlaced(s, th);
  const item = list[form.idx];
  if (!item) {
    const parents = [...new Set(list.flatMap((i) => (i.form ? [i.form.parent] : [])))];
    for (const p of parents) void declineForm(th, p);
    return;
  }
  if (item.form) {
    void declineForm(th, item.form.parent);
    return;
  }
  if (item.kind === "script") return;
  if (item.kind === "permission") {
    const i = refuseIndex(item);
    if (i < 0) return;
    const next = select(form, list, i);
    const r = readyAnswers([item], next)[0];
    if (!refuse || !r) {
      setForm(th, next);
      return;
    }
    setForm(th, afterSend(next, [item.id]));
    void commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.comment }, payloadFor(r.item, r)).then((sent) => {
      if (!sent) giveAnswersBack(th, next, [item.id]);
    });
    return;
  }
  setForm(th, clearAnswer(form, item.id));
  if (refuse) dismissItem(item.id);
}

async function declineForm(th: number, parentId: number) {
  const parent = getState().items.find((i) => i.id === parentId);
  if (!parent) return;
  const form = formOf(th);
  const ids = expandForms([parent]).map((p) => p.id);
  setForm(th, afterSend(form, ids));
  if (!(await commitAnswer(parent, { ans: "", label: t("Declined"), note: "" }, { answers: {} }))) giveAnswersBack(th, form, ids);
  setTimeout(() => (document.getElementById("prompt") ?? document.getElementById("msgbox"))?.focus(), 0);
}
