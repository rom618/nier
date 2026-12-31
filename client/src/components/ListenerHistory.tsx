import { Fragment, useEffect, useState } from "react";
import type { ListenerView, SignalRow } from "../api/types";
import { checksFailed, clock, dayAndClock, didWords, holdLine, lastCallWords, nextCheck, signalText, statusWords, switchOf, todayLine } from "../logic/listeners";
import { fail, openAt } from "../store/actions";
import { checkListener, listSignals, loadListeners, switchListener } from "../store/listeners";
import { useStore } from "../store/store";
import { known, t, tn } from "../lang";
import { T } from "../lang/T";
import { IconLeft } from "./Icon";
import { Btn, IconBtn, LinkBtn, useNow } from "./Primitives";

const PAGE = 50;
const WAITING_SHOWN = 3;

type Props = { listener: ListenerView; still: boolean; onBack: () => void; onEdit: () => void; onConnect: () => void };

function useSignals(l: ListenerView, setError: (e: string) => void) {
  const [rows, setRows] = useState<SignalRow[] | null>(null);
  const [more, setMore] = useState(false);
  useEffect(() => {
    listSignals(l.id)
      .then((page) => {
        setRows(page);
        setMore(page.length === PAGE);
      })
      .catch((e) => setError(fail(e)));
  }, [l.id, l.status, l.waiting, l.last_signal?.ts]);
  const older = () => {
    listSignals(l.id, rows?.at(-1)?.id)
      .then((page) => {
        setRows((have) => [...(have ?? []), ...page]);
        setMore(page.length === PAGE);
      })
      .catch((e) => setError(fail(e)));
  };
  return { rows, more, older };
}

export function ListenerHistory({ listener: l, still, onBack, onEdit, onConnect }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const { rows, more, older } = useSignals(l, setError);
  const now = useNow(30_000);
  const topic = useStore((s) => s.topics.find((t) => t.threads.some((x) => x.id === l.thread_id))?.id);
  const act = (run: () => Promise<unknown>) => {
    setError(null);
    return run()
      .then(() => (topic === undefined ? undefined : loadListeners(topic)))
      .catch((e) => setError(fail(e)));
  };
  const flip = switchOf(l);
  const held = l.status === "on_hold";
  const failedChecks = checksFailed(l);
  const failedRun = l.status === "failing" && !failedChecks;
  const check =
    !still && l.source !== "webhook" && !l.off_by ? (
      <Btn
        small
        loading={checking}
        onClick={() => {
          setChecking(true);
          void act(() => checkListener(l.id)).then(() => setChecking(false));
        }}
      >
        {t("Check now")}
      </Btn>
    ) : null;
  const flipBtn = (
    <Btn small onClick={() => void act(() => switchListener(l.id, flip.to))}>
      {t(flip.label)}
    </Btn>
  );
  return (
    <div className="lpage">
      <div className="lsh">
        <IconBtn aria-label={t("Back to the listeners")} onClick={onBack}>
          <IconLeft />
        </IconBtn>
        <b>{l.name}</b>
        {!still && l.source === "webhook" && (
          <Btn small onClick={onConnect}>
            {t("Address")}
          </Btn>
        )}
        {!failedChecks && check}
        {!still && !held && flipBtn}
        {!still && (
          <Btn small onClick={onEdit}>
            {t("Edit")}
          </Btn>
        )}
      </div>
      <div className="lbody">
        {error && (
          <p className="bad lerr" role="alert">
            {error}
          </p>
        )}
        {held && (
          <div className="warnbox hold">
            <div>
              <b>{statusWords(l, now).text}</b>
              {holdLine(l, now)}
            </div>
            {!still && flipBtn}
          </div>
        )}
        {failedChecks && (
          <div className="warnbox">
            <div>
              <b>{t("The last {count} checks failed", { count: l.fails })}</b>
              {l.last_error && <code>{known(l.last_error)}</code>}
            </div>
            {check}
          </div>
        )}
        {failedRun && (
          <div className="warnbox">
            <div>
              <b>{t("The last command failed")}</b>
              {l.last_error && <code>{known(l.last_error)}</code>}
            </div>
          </div>
        )}
        <Facts l={l} now={now} />
        {rows && <Signals l={l} rows={rows} now={now} />}
        {more && (
          <LinkBtn className="lolder" onClick={older}>
            {t("Older signals")}
          </LinkBtn>
        )}
      </div>
      <div className="lsf">
        {held ? <span title={t("Past 1,000, the oldest go and Nier says how many")}>{t("The last 1,000 are kept, also after the conversation ends or Nier restarts")}</span> : <span>{t("Kept for 30 days")}</span>}
      </div>
    </div>
  );
}

function ListensFor({ l }: { l: ListenerView }) {
  if (l.source === "command")
    return (
      <>
        <T k="the command <code>{target}</code>" v={{ target: l.target ?? "" }} tags={{ code: (text) => <code>{text}</code> }} />
      </>
    );
  if (l.source === "file")
    return (
      <>
        <T k="the file <code>{target}</code>" v={{ target: l.target ?? "" }} tags={{ code: (text) => <code>{text}</code> }} />
      </>
    );
  if (!l.field) return <>{t("a webhook")}</>;
  return (
    <>
      <T k="a webhook, when <code>{field}</code> is <code>{values}</code>" v={{ field: l.field, values: l.field_values?.join(", ") ?? "" }} tags={{ code: (text) => <code>{text}</code> }} />
    </>
  );
}

function Fact({ name, children }: { name: string; children: React.ReactNode }) {
  return (
    <>
      <dt>{name}</dt>
      <dd>{children}</dd>
    </>
  );
}

function LastLook({ l, now }: { l: ListenerView; now: number }) {
  if (l.source === "webhook") return <Fact name={t("Last call")}>{lastCallWords(l, now)}</Fact>;
  const at = l.last_check ? clock(l.last_check) : t("None yet##check");
  return <Fact name={t("Last check")}>{l.last_check && l.fails > 0 ? t("{time}, failed", { time: at }) : at}</Fact>;
}

function Facts({ l, now }: { l: ListenerView; now: number }) {
  const status = statusWords(l, now).text;
  const next = l.status === "listening" && l.next_check ? t("{status}, next check {when}", { status, when: nextCheck(l.next_check, now) }) : status;
  const lost = l.lost > 0 && <Fact name={t("Not kept")}>{tn(l.lost, "1 older signal", "{n} older signals")}</Fact>;
  const today = <Fact name={t("Today")}>{todayLine(l)}</Fact>;
  if (checksFailed(l))
    return (
      <dl className="hstat">
        <Fact name={l.source === "file" ? t("File") : t("Command")}>
          <code>{l.target}</code>
        </Fact>
        <Fact name={t("Last good check")}>{l.last_good ? dayAndClock(l.last_good, now) : t("None yet##check")}</Fact>
        {l.next_check && <Fact name={t("Next check")}>{nextCheck(l.next_check, now)}</Fact>}
        {today}
        {lost}
      </dl>
    );
  return (
    <dl className="hstat">
      {l.status === "on_hold" ? (
        <Fact name={t("Listens for")}>
          <ListensFor l={l} />
        </Fact>
      ) : (
        <Fact name={t("Status")}>{next}</Fact>
      )}
      {l.status === "on_hold" ? today : <LastLook l={l} now={now} />}
      {l.status === "on_hold" ? <LastLook l={l} now={now} /> : today}
      {lost}
    </dl>
  );
}

function Signals({ l, rows, now }: { l: ListenerView; rows: SignalRow[]; now: number }) {
  const [all, setAll] = useState(false);
  if (!rows.length) return <p className="lnone">{t("No signal yet.")}</p>;
  let waiting = 0;
  while (rows[waiting]?.state === "waiting") waiting++;
  const folded = !all && waiting > WAITING_SHOWN;
  return (
    <table className="lst">
      <thead>
        <tr>
          <th className="h1">{t("When")}</th>
          <th className="h2">{t("Signal")}</th>
          <th>{t("What Nier did")}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row, i) => {
          if (folded && i >= WAITING_SHOWN && i < waiting)
            return i === WAITING_SHOWN ? (
              <tr key={row.id}>
                <td colSpan={3}>
                  <LinkBtn onClick={() => setAll(true)}>{t("{count} more waiting", { count: Math.max(l.waiting, waiting) - WAITING_SHOWN })}</LinkBtn>
                </td>
              </tr>
            ) : (
              <Fragment key={row.id} />
            );
          const did = didWords(rows, i, !!l.held_by);
          return (
            <tr key={row.id}>
              <td className="nowrap">{dayAndClock(row.ts, now)}</td>
              <td>
                <div className="lsig">{signalText(l, row)}</div>
              </td>
              <td>
                {did.text}
                {did.open !== undefined && <LinkBtn onClick={() => void openAt(l.thread_id, did.open!)}>{t("Open")}</LinkBtn>}
                {did.sub && <small>{did.sub}</small>}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
