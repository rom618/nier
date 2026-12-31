import { useState } from "react";
import type { SplitOut } from "../api/types";
import { type SplitForm, movableThreads, splitParts, splitReady } from "../logic/split";
import { runSplit, setModal } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, Modal } from "./Primitives";
import { t, told } from "../lang";

export function SplitSheet() {
  const sp = useStore((s) => s.split);
  const topic = useStore((s) => (s.split ? s.topics.find((t) => t.id === s.split!.topic) : undefined));
  const [form, setForm] = useState<SplitForm>(() => ({ name: "", goal: "", threads: [], range: sp?.range ? { thread_id: sp.range.thread_id, from_event: sp.range.from_event } : null }));
  const [out, setOut] = useState<SplitOut | null>(null);
  const [busy, setBusy] = useState(false);
  if (!sp || !topic) return null;
  const edit = (patch: Partial<SplitForm>) => {
    setForm({ ...form, ...patch });
    setOut(null);
  };
  const rangeThread = sp.range ? topic.threads.find((t) => t.id === sp.range!.thread_id) : undefined;
  const threads = movableThreads(topic, sp.range?.thread_id ?? null);
  const go = async (dryRun: boolean) => {
    setBusy(true);
    const r = await runSplit(splitParts(form), dryRun);
    setBusy(false);
    if (dryRun) setOut(r);
  };
  return (
    <Modal id="split" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="swg" style={{ padding: "var(--space-4) var(--space-5) 0" }}>
          {t("Split {name} into a new topic", { name: topic.name })}
        </div>
        <div className="rwc" id="splitc">
          <label className="spf">
            <span>{t("Name")}</span>
            <input id="splitName" value={form.name} autoFocus autoComplete="off" onChange={(e) => edit({ name: e.target.value })} />
          </label>
          <label className="spf">
            <span>{t("Goal")}</span>
            <input id="splitGoal" value={form.goal} placeholder={t("optional")} autoComplete="off" onChange={(e) => edit({ goal: e.target.value })} />
          </label>
          {sp.range && (
            <label className="spc" title={t("This message and every later one of the thread become the first thread of the new topic")}>
              <input type="checkbox" id="splitRange" checked={form.range !== null} onChange={(e) => edit({ range: e.target.checked ? { thread_id: sp.range!.thread_id, from_event: sp.range!.from_event } : null })} />
              <span>
                {t('From "{label}" to the end of {title}', { label: sp.range.label, title: rangeThread?.title ?? t("this thread") })}
              </span>
            </label>
          )}
          {threads.length > 0 && <div className="spl">{t("Whole threads to move")}</div>}
          {threads.map((th) => (
            <label key={th.id} className="spc">
              <input type="checkbox" data-thread={th.id} checked={form.threads.includes(th.id)} onChange={(e) => edit({ threads: e.target.checked ? [...form.threads, th.id] : form.threads.filter((x) => x !== th.id) })} />
              <span>{th.title}</span>
            </label>
          ))}
          {out && (
            <>
              <p id="splitSummary">{told(out.said, out.summary)}</p>
              <ul className="mvplan">
                {out.plan.map((l, i) => (
                  <li key={i}>{told(out.plan_said?.[i], l)}</li>
                ))}
              </ul>
            </>
          )}
          <div className="rwb">
            {out ? (
              <Btn variant="primary" id="splitApply" loading={busy} onClick={() => void go(false)}>
                {t("Split")}
              </Btn>
            ) : (
              <Btn variant="primary" id="splitPreview" loading={busy} disabled={!splitReady(form)} onClick={() => void go(true)}>
                {t("Preview")}
              </Btn>
            )}
            <Btn id="splitCancel" onClick={() => setModal(null)}>
              {t("Never mind")}
            </Btn>
          </div>
        </div>
      </div>
    </Modal>
  );
}
