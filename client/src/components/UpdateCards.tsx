import { useEffect, useMemo, useState } from "react";
import type { UpdateChange, UpdatePrompt, UpdateRow, UpdateUndo } from "../api/types";
import { STATE_WORD, changeCount, counted, doneLine, folded, mark, mayChange, partlyUndone, sentence, settledLine, stateLabel, stays, undoLine, waitLine, type UpdateMark } from "../logic/updates";
import { answerUpdate, undoUpdate, updateChanges, updateRows } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, LinkBtn, useNow } from "./Primitives";
import { known, t, tn } from "../lang";

const MARKS: Record<UpdateMark, React.ReactNode> = {
  dot: <i className="dot" />,
  hollow: <i className="dot hollow" />,
  spin: <i className="spin" />,
  ok: <span className="okc">{"\u2713"}</span>,
  bad: <span className="bad">{"\u2715"}</span>,
  halt: <span className="halt">{"\u25a0"}</span>,
};

function Head({ u }: { u: UpdatePrompt }) {
  const now = useNow();
  return (
    <div className="uphead">
      <span className="ind">{MARKS[mark(u)]}</span>
      <b>{known(u.title)}</b>
      <span className="fst">{stateLabel(u, now)}</span>
    </div>
  );
}

function Facts({ u }: { u: UpdatePrompt }) {
  const [rows, setRows] = useState<UpdateRow[] | null>(null);
  const show = () => (rows ? setRows(null) : void updateRows(u.id).then(setRows));
  return (
    <>
      <p className="upwhy">{known(u.why)}</p>
      <dl className="upfacts">
        <dt>{t("Works on")}</dt>
        <dd>
          {u.subject === "topic" ? counted(u, u.found) : tn(u.found, "{n} open task", "{n} open tasks")}{" "}
          <LinkBtn onClick={show}>{rows ? t("Hide them") : t("Show them")}</LinkBtn>
        </dd>
        <dt>{t("May change")}</dt>
        <dd title={t("Nier refuses any other change through its own tools.")}>{mayChange(u)}</dd>
        <dt>{t("Never touches")}</dt>
        <dd>{known(u.never_touches)}</dd>
        <dt>{t("Runs with")}</dt>
        <dd>
          {u.model} {"\u00b7"} {t("{effort} effort", { effort: u.effort })}
        </dd>
      </dl>
      {rows && (
        <ul className="uplist">
          {rows.map((r) => (
            <li key={r.id}>{r.label}</li>
          ))}
        </ul>
      )}
      <details className="task">
        <summary>{t("Read the full prompt")}</summary>
        <pre>{u.prompt}</pre>
      </details>
    </>
  );
}

function Waiting({ u }: { u: UpdatePrompt }) {
  const [words, setWords] = useState(u.words ?? "");
  const offered = u.state === "offered";
  const input = offered || !!u.words;
  const send = (choice: "accept" | "later" | "skip") => void answerUpdate(u.id, choice, input ? words : null);
  return (
    <>
      {u.subject && <Facts u={u} />}
      {u.subject && input && <input className="upwords" aria-label={t("Anything to add?")} placeholder={t("Anything to add? Example: keep garden tasks")} value={words} maxLength={2000} onChange={(e) => setWords(e.target.value)} />}
      <div className="rcacts">
        {u.subject && (
          <Btn variant="primary" small data-act="up-accept" title={t("Starts now, in this conversation")} onClick={() => send("accept")}>
            {t("Accept")}
          </Btn>
        )}
        {offered && (
          <LinkBtn data-act="up-later" title={t("Keeps the card, without asking again")} onClick={() => send("later")}>
            {t("Later")}
          </LinkBtn>
        )}
        <LinkBtn data-act="up-skip" title={t("Folds the card. You can still accept it")} onClick={() => send("skip")}>
          {t("Skip")}
        </LinkBtn>
      </div>
    </>
  );
}

function Changes({ id }: { id: string }) {
  const [list, setList] = useState<UpdateChange[] | null>(null);
  useEffect(() => {
    void updateChanges(id).then(setList);
  }, [id]);
  return (
    <ul className="uplist">
      {list?.map((c) => (
        <li key={c.applied_id}>
          {known(c.summary)}
          {c.undone && <span> {"\u00b7"} {t("undone##change")}</span>}
        </li>
      ))}
    </ul>
  );
}

function Confirm({ u, preview, close }: { u: UpdatePrompt; preview: UpdateUndo; close: () => void }) {
  const [shown, setShown] = useState(false);
  return (
    <>
      <div className="upline">{t("Undo this update?")}</div>
      <div className="uplan">
        <ul>
          <li>
            {undoLine(preview)} <LinkBtn onClick={() => setShown(!shown)}>{shown ? t("Hide them") : t("Show them")}</LinkBtn>
            {shown && (
              <ul className="uplist">
                {preview.undone.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ul>
            )}
          </li>
          {preview.refused.map((r, i) => (
            <li key={i}>
              {t("1 stays: \u201c{what}\u201d. {why}.", { what: r.what, why: sentence(stays(r)) })}
            </li>
          ))}
        </ul>
      </div>
      <div className="rcacts">
        <Btn variant="primary" small data-act="up-confirm" onClick={() => void undoUpdate(u.id, false).then(close)}>
          {t("Confirm undo")}
        </Btn>
        <LinkBtn onClick={close}>{t("Cancel")}</LinkBtn>
      </div>
    </>
  );
}

function PartlyUndone({ u }: { u: UpdatePrompt }) {
  const [preview, setPreview] = useState<UpdateUndo | null>(null);
  const run = u.run!;
  const total = changeCount(run.changes);
  useEffect(() => {
    if (run.standing > 0) void undoUpdate(u.id, true).then(setPreview);
  }, [u.id, run.standing]);
  return (
    <>
      <div className="upline">
        {t("{n} of {total} changes undone.", { n: total - run.standing, total })} {tn(run.standing, "{n} stays as it is:", "{n} stay as they are:")}
      </div>
      <ul className="uplist">
        {preview?.refused.map((r, i) => (
          <li key={i}>
            {r.what} <span>{"\u00b7"} {stays(r)}</span>
          </li>
        ))}
      </ul>
      <div className="rcacts">
        <LinkBtn data-act="up-rest" title={t("Works once it is back as the update left it")} onClick={() => void undoUpdate(u.id, false)}>
          {t("Undo the rest")}
        </LinkBtn>
      </div>
    </>
  );
}

function Ended({ u }: { u: UpdatePrompt }) {
  const [preview, setPreview] = useState<UpdateUndo | null>(null);
  const [changes, setChanges] = useState(false);
  if (preview) return <Confirm u={u} preview={preview} close={() => setPreview(null)} />;
  const run = u.run;
  const failed = u.state === "failed";
  const total = run ? changeCount(run.changes) : 0;
  const undo = !!run && run.standing > 0;
  const askUndo = () => void undoUpdate(u.id, true).then(setPreview);
  return (
    <>
      {failed ? <div className="upfail">{run?.reason && known(run.reason)}</div> : <div className="upline">{doneLine(u)}</div>}
      {run && (failed ? run.left.length > 0 : run.kept.length > 0) && (
        <ul className="uplist">
          {failed
            ? run.left.map((r) => <li key={r.id}>{r.label}</li>)
            : run.kept.map((r) => (
                <li key={`${r.subject}${r.id}`}>
                  {r.label} <span>{"\u00b7"} {known(r.reason)}</span>
                </li>
              ))}
        </ul>
      )}
      {failed && undo && (
        <div className="upline">
          {tn(run.standing, "{n} change was made. It stays until you undo it.", "{n} changes were made. They stay until you undo them.")}
        </div>
      )}
      <div className="rcacts">
        {failed && u.subject && (
          <Btn variant="primary" small data-act="up-again" title={t("Takes only what is left")} onClick={() => void answerUpdate(u.id, "accept", null)}>
            {t("Run again")}
          </Btn>
        )}
        {undo && (
          <Btn small data-act="up-undo" title={t("Shows what goes back before doing it")} onClick={askUndo}>
            {t("Undo")}
          </Btn>
        )}
        {failed ? (
          <LinkBtn data-act="up-leave" onClick={() => void answerUpdate(u.id, "skip", null)}>
            {t("Leave it")}
          </LinkBtn>
        ) : (
          total > 0 && <LinkBtn onClick={() => setChanges(!changes)}>{changes ? t("Hide the changes") : tn(total, "Show the {n} change", "Show the {n} changes")}</LinkBtn>
        )}
      </div>
      {changes && <Changes id={u.id} />}
    </>
  );
}

function Folded({ u }: { u: UpdatePrompt }) {
  const [read, setRead] = useState(false);
  return (
    <>
      <div className="routecard upcard uprow" data-update={u.id}>
        <span className="ind">{MARKS.halt}</span>
        <span className="upn">
          {known(u.title)} {"\u00b7"} {t(STATE_WORD[u.state])}
        </span>
        {u.subject && (
          <>
            <LinkBtn onClick={() => setRead(!read)}>{read ? t("Close") : t("Read##card")}</LinkBtn>
            <Btn small data-act="up-accept" onClick={() => void answerUpdate(u.id, "accept", null)}>
              {t("Accept")}
            </Btn>
          </>
        )}
      </div>
      {read && (
        <div className="routecard upcard">
          <Facts u={u} />
        </div>
      )}
    </>
  );
}

function Body({ u, all }: { u: UpdatePrompt; all: UpdatePrompt[] }) {
  if (partlyUndone(u)) return <PartlyUndone u={u} />;
  if (u.state === "offered" || u.state === "later") return <Waiting u={u} />;
  if (u.state === "done" || u.state === "failed") return <Ended u={u} />;
  if (u.state === "accepted") {
    return (
      <>
        <div className="upline">{waitLine(u, all)}</div>
        <div className="rcacts">
          <LinkBtn data-act="up-later" onClick={() => void answerUpdate(u.id, "later", null)}>
            {t("Later")}
          </LinkBtn>
          <LinkBtn data-act="up-skip" onClick={() => void answerUpdate(u.id, "skip", null)}>
            {t("Skip")}
          </LinkBtn>
        </div>
      </>
    );
  }
  return (
    <>
      <div className="upline">{settledLine(u)}</div>
      <div className="rcacts">
        <Btn small data-act="up-stop" title={t("What was changed stays until you undo it")} onClick={() => void answerUpdate(u.id, "stop", null)}>
          {t("Stop")}
        </Btn>
      </div>
    </>
  );
}

export function UpdateCards({ thread }: { thread: number | undefined }) {
  const all = useStore((s) => s.updates);
  const list = useMemo(() => all.filter((u) => u.thread_id === thread), [all, thread]);
  if (!list.length) return null;
  return (
    <div className="routecards" id="updatecards">
      {list.map((u) =>
        folded(u) ? (
          <Folded key={u.id} u={u} />
        ) : (
          <div className="routecard upcard" data-update={u.id} data-state={u.state} key={`${u.id}-${u.state}`}>
            <Head u={u} />
            <Body u={u} all={all} />
          </div>
        ),
      )}
    </div>
  );
}
