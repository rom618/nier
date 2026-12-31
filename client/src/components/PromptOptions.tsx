import type { Item } from "../api/types";
import { type FormState, answerText, choicesOf, cursorOf, isAnswered, isPicked, reviewCursor, takesNote } from "../logic/promptForm";
import { MdInline, onLink } from "./Md";
import { denyPrompt, promptNote, promptSelect, promptSubmit, promptTab } from "../store/actions";
import { scriptLabel } from "../logic/topics";
import { FormField } from "./PromptField";
import { t as tr } from "../lang";

export const ownsField = (item: Item): boolean => (!!item.form || item.kind === "question") && choicesOf(item).some((c) => c.free);

export function OptionList({ item, form }: { item: Item; form: FormState }) {
  const own = ownsField(item);
  return (
    <div className="opts" role={item.form?.multi ? "group" : "radiogroup"}>
      {choicesOf(item).map((c, i) => {
        if (c.next || (own && c.free)) return null;
        const on = isPicked(item, form, i);
        const kb = cursorOf(form, item) === i;
        return (
          <div
            key={c.label}
            tabIndex={0}
            className={`opt${on ? " on" : ""}${kb ? " cur" : ""}${c.desc ? " hasd" : ""}`}
            role={item.form?.multi ? "checkbox" : "radio"}
            aria-checked={on}
            onClick={(e) => !onLink(e) && promptSelect(i)}
          >
            <span className="optn" aria-hidden="true">{i + 1}</span>
            <span className="optt">
              <span className="optl">
                <MdInline source={c.label} />
              </span>
              {c.desc && (
                <span className="optd">
                  <MdInline source={c.desc} />
                </span>
              )}
            </span>
            <i className={item.form?.multi ? "cb" : "rd"} aria-hidden="true" />
          </div>
        );
      })}
    </div>
  );
}

export function NextRow({ item, form }: { item: Item; form: FormState }) {
  const i = choicesOf(item).findIndex((c) => c.next);
  if (i < 0) return null;
  return (
    <button className={`opt nextrow${cursorOf(form, item) === i ? " cur" : ""}`} data-act="next" onClick={() => promptSelect(i)}>
      <span className="optn" aria-hidden="true">{i + 1}</span>
      <span className="optt">
        <span className="optl">{choicesOf(item)[i].label}</span>
      </span>
    </button>
  );
}

export function ReviewList({ items, form }: { items: Item[]; form: FormState }) {
  const at = reviewCursor(form, items.length);
  return (
    <div className="rvl">
      {items.map((t, i) => {
        const none = t.kind === "script" ? !t.run : !isAnswered(t, form);
        const a = t.kind === "script" ? (t.run ? tr("running") : tr("not run yet")) : none ? tr("not answered") : answerText(t, form);
        return (
          <button key={t.id} className={`rvr${at === i ? " cur" : ""}`} onClick={() => promptTab(i)}>
            <span className="rvq">{t.kind === "script" ? scriptLabel(t).name || t.text : t.text}</span>
            <span className={`rva${none ? " none" : ""}`}>{a}</span>
          </button>
        );
      })}
      {takesNote(items) && <FormField className="pfin" label={tr("Anything to add?")} placeholder={tr("Anything to add for the agent (optional)")} value={form.note ?? ""} onText={promptNote} />}
      <div className="opts rvacts">
        <button className={`opt${at === items.length ? " cur" : ""}`} data-act="review-submit" onClick={promptSubmit}>
          <span className="optn" aria-hidden="true">1</span>
          <span className="optl">{tr("Submit answers")}</span>
        </button>
        <button className={`opt${at === items.length + 1 ? " cur" : ""}`} data-act="review-cancel" onClick={() => denyPrompt(true)}>
          <span className="optn" aria-hidden="true">2</span>
          <span className="optl">{tr("Cancel")}</span>
        </button>
      </div>
    </div>
  );
}

export function previewOf(item: Item | null, form: FormState): string | undefined {
  if (!item?.form || item.form.multi) return undefined;
  const cs = choicesOf(item);
  if (!cs.some((c) => c.preview)) return undefined;
  return cs[cursorOf(form, item)]?.preview ?? "";
}
