import { useMemo, useState } from "react";
import type { Dispatch } from "../api/types";
import { type DispatchState, WORDS, sentWhen, totals, unseen } from "../logic/sent";
import { openTarget } from "../store/actions";
import { loadLocal, saveLocal, useStore } from "../store/store";
import { Btn, Ind, useMobile, useNow } from "./Primitives";
import { t } from "../lang";

const OPEN_KEY = "nier-sent-open";

const MARK: Record<DispatchState, "needs" | "working" | "turn" | "fail" | "none"> = { waiting: "needs", not_delivered: "fail", working: "working", finished: "turn", answered: "turn", no_answer: "none" };

function Row({ d, now, mobile }: { d: Dispatch; now: number; mobile: boolean }) {
  const open = () => void openTarget({ topic_id: d.topic_id, topic: d.topic, thread_id: d.thread_id });
  const inside = (
    <>
      <Ind mark={MARK[d.state]} />
      <b>{d.topic}</b>
      <span className="what">{d.message}</span>
      <span className={`st ${d.state}`}>
        {t(WORDS[d.state].full)} {"\u00b7"} {sentWhen(d.sent_at, now)}
      </span>
    </>
  );
  if (mobile)
    return (
      <li>
        <button className="sr" data-act="open-topic" aria-label={t("Open {name}: {message}, {state}", { name: d.topic, message: d.message, state: t(WORDS[d.state].full) })} onClick={open}>
          {inside}
          <span className="rchev go" />
        </button>
      </li>
    );
  return (
    <li className="sr">
      {inside}
      <Btn small data-act="open-topic" onClick={open}>
        {t("Open {name}", { name: d.topic })}
      </Btn>
      {d.answer && <span className="ans">{`\u201c${d.answer}\u201d`}</span>}
    </li>
  );
}

/** What Chat sent to topics and the person has not seen since: one line that opens. */
export function SentStrip() {
  const sent = useStore((s) => s.sent);
  const [open, setOpen] = useState(() => loadLocal(OPEN_KEY) === "1");
  const mobile = useMobile();
  const now = useNow(60000);
  const list = useMemo(() => unseen(sent), [sent]);
  if (!list.length) return null;
  const toggle = () => {
    saveLocal(OPEN_KEY, open ? "0" : "1");
    setOpen(!open);
  };
  return (
    <section className="sentstrip" id="sentstrip" aria-label={t("Sent to topics")}>
      <button className={`sum${open ? " open" : ""}`} aria-expanded={open} onClick={toggle}>
        <b>{t("Sent")}</b>
        {totals(mobile ? list.map((d) => (d.state === "finished" ? { ...d, state: "answered" as const } : d)) : list).map((x) => (
          <span key={x.state} data-state={x.state}>
            <Ind mark={MARK[x.state]} />
            {x.count} {t(mobile ? WORDS[x.state].short : WORDS[x.state].full)}
          </span>
        ))}
        <span className="rchev" />
      </button>
      {open && (
        <ul>
          {list.map((d) => (
            <Row key={d.event_id} d={d} now={now} mobile={mobile} />
          ))}
        </ul>
      )}
    </section>
  );
}
