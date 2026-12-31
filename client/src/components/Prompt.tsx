import { useEffect, useRef } from "react";
import type { Item } from "../api/types";
import { diffOf } from "../logic/diff";
import { ageStr, minutesSince } from "../logic/format";
import { type FormState, choicesOf, chatOffered, cursorOf, formSends, initialForm, isAnswered, isLone, isPicked, loneFree, placed, planSend, readyAnswers, takesComment, showsFree, planOf, prefaceOf } from "../logic/promptForm";
import { promptChat, promptClamp, promptFree, promptGo, promptTab, dismissItem, runScript, sendAnswers } from "../store/actions";
import { promptKey } from "../keyboard";
import { scriptLabel } from "../logic/topics";
import { adminWordsOf, blockerList, blockersOf } from "../store/selectors";
import { listenerProposal } from "../logic/listeners";
import { getState, set, useStore } from "../store/store";
import { Btn, useNow } from "./Primitives";
import { DiffView } from "./DiffView";
import { MdInline } from "./Md";
import { ListenerCard } from "./ListenerCard";
import { PlanPage } from "./PlanPage";
import { ScriptText } from "./ScriptText";
import { FormField, FormFiles } from "./PromptField";
import { NextRow, OptionList, ReviewList, ownsField, previewOf } from "./PromptOptions";
import { DROP_AT, TABN, tabLabelsOf } from "./PromptTabs";
import { t } from "../lang";

export function usePrompt(): {
  items: Item[];
  form: FormState;
  thread: number | null;
} {
  const all = useStore((s) => s.items);
  const sending = useStore((s) => s.sending);
  const forms = useStore((s) => s.forms);
  const thread = useStore((s) => s.current);
  const lastKeyAt = useStore((s) => (s.current === null ? undefined : s.typedAt[s.current]));
  const held = useStore((s) => s.formHold);
  const items = blockerList(all, sending, thread, { thread, lastKeyAt, held, now: Date.now() });
  const form = placed((thread !== null && forms[thread]) || initialForm(), items);
  return { items, form, thread };
}

export function Prompt() {
  const { items, form } = usePrompt();
  const now = useNow(30000);
  const viewScript = useStore((s) => s.viewScriptId);
  const admin = useStore(adminWordsOf);
  const itemNote = useStore((s) => s.itemNote);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const tabsRef = useRef<HTMLDivElement>(null);
  const n = items.length;
  const idx = Math.min(form.idx, n);

  useEffect(() => {
    promptClamp();
  }, [n]);

  const wantsInput = idx < n && showsFree(items[idx], form);
  useEffect(() => {
    const field = inputRef.current;
    if (!wantsInput || !field || document.activeElement === field) return;
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
  }, [wantsInput, idx, form.msg]);

  useEffect(() => {
    const box = tabsRef.current;
    const on = box?.querySelector<HTMLElement>(".ptab.on");
    if (box && on) box.scrollLeft = Math.max(0, on.offsetLeft - (box.clientWidth - on.offsetWidth) / 2);
  }, [idx, n]);

  useEffect(() => {
    const a = document.activeElement;
    if (n && (!a || a === document.body || a.id === "msgbox")) boxRef.current?.focus({ preventScroll: true });
  });

  if (!n) return null;
  const lone = isLone(items);
  const asked = new Set(items.filter((i) => i.kind === "question").map((i) => i.form?.parent ?? i.id)).size;
  const cnt = readyAnswers(items, form).length + formSends(items, form).length;
  const toSend = planSend(items, form);
  const canSend = !!(toSend.ready.length || toSend.forms.length);
  const item = idx < n ? items[idx] : null;
  const preview = previewOf(item, form);
  const tabLabels = tabLabelsOf(items);
  const tabNums = new Set(items.map((t) => (t.form ? t.form.header : TABN[t.kind]))).size < n;
  const plan = item ? planOf(item) : null;
  const preface = item ? prefaceOf(item) : null;
  const listener = item ? listenerProposal(item) : null;

  return (
    <div
      className="prompt"
      id="prompt"
      ref={boxRef}
      tabIndex={-1}
      onKeyDown={(e) => {
        if (getState().modal !== null || document.querySelector('#ac, [role="menu"], [role="dialog"]')) return;
        if (promptKey(e.nativeEvent) || e.key === "Escape") e.stopPropagation();
      }}
    >
      <div className="prh">
        {n > DROP_AT ? (
          <div className="ptabs pdropw">
            <span className="ptab on pdrop" aria-hidden="true">
              {idx < n ? `${idx + 1}/${n} ${tabLabels[idx]}` : t("Review##answers")} {"\u25BE"}
            </span>
            <select
              className="pdsel"
              aria-label={t("Question")}
              value={idx}
              onChange={(e) => {
                promptTab(Number(e.target.value));
                e.target.blur();
              }}
            >
              {items.map((t, i) => (
                <option key={t.id} value={i}>
                  {`${i + 1}. ${tabLabels[i]}${isAnswered(t, form) ? " \u2713" : ""}`}
                </option>
              ))}
              <option value={n}>{t("Review##answers")}</option>
            </select>
          </div>
        ) : (
          <div className="ptabs" role="tablist" ref={tabsRef}>
            {items.map((t, i) => (
              <button key={t.id} className={`ptab${i === idx ? " on" : ""}`} role="tab" aria-selected={i === idx} title={t.form?.question ?? t.text} onClick={() => promptTab(i)}>
                {tabNums ? `${i + 1} ` : ""}
                {tabLabels[i]}
                {isAnswered(t, form) && (
                  <>
                    {" "}
                    <span className="okc">{"\u2713"}</span>
                  </>
                )}
              </button>
            ))}
          </div>
        )}
        <div className="prnav2">
          {!lone && n <= DROP_AT && (
            <button className={`ptab${idx === n ? " on" : ""}`} role="tab" aria-selected={idx === n} onClick={() => promptTab(n)}>
              {t("Review##answers")}
            </button>
          )}
          {asked > 1 && <span className="prn">{t("{n} forms", { n: asked })}</span>}
          {item && <span className="prw">{t("waiting {time}", { time: ageStr(minutesSince(item.created, now)) })}</span>}
          {!lone && (
            <Btn small variant="ghost" disabled={idx === 0} onClick={() => promptGo(-1)}>
              {t("Previous")}
            </Btn>
          )}
          {lone ? (
            <Btn small variant="primary" disabled={!cnt} data-pr="send" onClick={() => void sendAnswers()}>
              {t("Send")}
            </Btn>
          ) : idx < n ? (
            <Btn small onClick={() => promptGo(1)}>
              {idx === n - 1 ? t("Review##answers") : t("Next")}
            </Btn>
          ) : (
            <Btn small variant="primary" disabled={!canSend} data-pr="send" onClick={() => void sendAnswers()}>
              {cnt ? t("Send answers ({n})", { n: cnt }) : t("Send answers")}
            </Btn>
          )}
        </div>
      </div>
      {item ? (
        <>
          {item.kind === "script" ? (
            <div className="prq scr">
              <code className="prname">{scriptLabel(item).name}</code>
              <span>{scriptLabel(item).what}</span>
            </div>
          ) : plan !== null ? (
            <p className="pkind">{t("Plan to approve")}</p>
          ) : (
            <>
              {preface !== null && (
                <div className="prpref" data-testid="preface">
                  <MdInline source={preface} />
                </div>
              )}
              <p className={`prq${item.kind === "permission" && item.plain ? " plain" : ""}`}>{item.kind === "permission" ? item.plain || item.text : <MdInline source={item.text} />}</p>
              {item.kind !== "permission" && <FormFiles text={[preface ?? "", item.text, ...choicesOf(item).flatMap((c) => [c.label, c.desc ?? ""])].join("\n")} />}
            </>
          )}
          <span className="prw prage">{t("waiting {time}", { time: ageStr(minutesSince(item.created, now)) })}</span>
          {listener && <ListenerCard item={item} proposal={listener} />}
          {plan !== null ? (
            <PlanPage source={plan} />
          ) : item.kind === "permission" && item.tool && diffOf(item.tool) ? (
            <DiffView tool={item.tool} />
          ) : (
            item.kind === "permission" && item.cmd?.trim() && <pre className="cmd">{item.cmd}</pre>
          )}
          {item.kind === "script" ? (
            item.run ? (
              <pre className="out">{item.run.lines.slice(-4).join("\n") || t("starting...")}</pre>
            ) : (
              <>
                <div className="actions practs">
                  <Btn small variant="primary" onClick={() => void runScript(item)}>
                    {item.sudo ? t(admin.promptRun) : t("Run")}
                  </Btn>
                  <Btn
                    small
                    onClick={() =>
                      set({
                        viewScriptId: viewScript === item.id ? null : item.id,
                      })
                    }
                  >
                    {viewScript === item.id ? t("Hide script") : t("View script")}
                  </Btn>
                  <Btn small variant="ghost" data-act="dismiss" onClick={() => dismissItem(item.id)}>
                    {t("Not now")}
                  </Btn>
                  {item.sudo && <span className="prw">{t(admin.asks)}</span>}
                </div>
                {(itemNote[item.id] || item.run_note) && <div className="fst">{itemNote[item.id] || item.run_note}</div>}
                {viewScript === item.id && <ScriptText item={item} />}
              </>
            )
          ) : (
            <>
              {!loneFree(item) && <div className="prhint">{item.form?.multi ? t("Several answers") : t("One answer")}</div>}
              <div className={`optwrap${preview !== undefined ? " withpv" : ""}`}>
                {!loneFree(item) && <OptionList item={item} form={form} />}
                {preview !== undefined && <pre className="optpv">{preview || " "}</pre>}
              </div>
              {(wantsInput || ownsField(item)) && (
                <FormField
                  key={item.id}
                  onText={(text) => promptFree(item.id, text)}
                  inputRef={inputRef}
                  className={`pfin${cursorOn(item, form) ? " cur" : ""}${isPickedFree(item, form) ? " on" : ""}`}
                  label={t("Your answer")}
                  placeholder={loneFree(item) ? t("Your answer") : t("Or write your own answer")}
                  value={form.answers[item.id]?.free ?? ""}
                />
              )}
              <NextRow item={item} form={form} />
              {form.msg && (
                <div className="prmsg" role="status">
                  {form.msg}
                </div>
              )}
              {chatOffered(item) && (
                <button className={`opt chat${cursorOf(form, item) === choicesOf(item).length ? " cur" : ""}`} data-act="chat" onClick={() => void promptChat(item)}>
                  <span className="optt">
                    <span className="optl">{t("Chat about this")}</span>
                    <span className="optd">{t("Skip the questions and talk about them in the chat")}</span>
                  </span>
                </button>
              )}
              {takesComment(item) && <FormField key={`c${item.id}`} onText={(text) => promptFree(item.id, text)} className="pfin pcom" label={t("Comment")} placeholder={plan !== null ? t("What to change in the plan") : t("Why not, or what to do instead (optional)")} value={form.answers[item.id]?.free ?? ""} />}
              <KeyHints item={item} lone={lone} />
            </>
          )}
        </>
      ) : (
        <ReviewList items={items} form={form} />
      )}
    </div>
  );
}

function KeyHints({ item, lone }: { item: Item; lone: boolean }) {
  const own = ownsField(item);
  const count = choicesOf(item).filter((c) => !c.next && !(own && c.free)).length;
  return (
    <div className="pkeys" aria-hidden="true">
      {!loneFree(item) && count > 0 && (
        <span>
          <kbd>1</kbd>
          {count > 1 && (
            <>
              -<kbd>{count}</kbd>
            </>
          )}{" "}
          {t("pick")}
        </span>
      )}
      <span>
        <kbd>{"\u2191"}</kbd>
        <kbd>{"\u2193"}</kbd> {t("move")}
      </span>
      {!lone && (
        <span>
          <kbd>{t("Tab")}</kbd> {t("next")}
        </span>
      )}
      <span>
        <kbd>{t("Enter")}</kbd> {t("submit")}
      </span>
      <span>
        <kbd>{t("Esc")}</kbd> {t("close")}
      </span>
    </div>
  );
}

const freeIndex = (item: Item): number => choicesOf(item).findIndex((c) => c.free);
const cursorOn = (item: Item, form: FormState): boolean => freeIndex(item) >= 0 && cursorOf(form, item) === freeIndex(item) && !loneFree(item);
const isPickedFree = (item: Item, form: FormState): boolean => freeIndex(item) >= 0 && isPicked(item, form, freeIndex(item)) && !loneFree(item);

export function promptOpen(): boolean {
  const s = getState();
  return blockersOf(s, s.current).length > 0;
}
