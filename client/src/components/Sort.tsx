import { useCallback, useEffect, useState } from "react";
import * as api from "../api/client";
import type { AcceptAllLine, AppliedView, ProposalView } from "../api/types";
import { NEEDS_TARGET, actionsFor, canAccept, canUndo, groupProposals, isSession, previewLines, sessionLabel, sessionProposals, title, whenLabel } from "../logic/sort";
import { refresh } from "../store/actions";
import { getState, set } from "../store/store";
import { IconLeft } from "./Icon";
import { Btn, IconBtn, LinkBtn } from "./Primitives";
import { UndoControl } from "./Undo";
import { t, tn, told } from "../lang";

type Tab = "proposals" | "applied";

function msg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function Row({ p, onDone, onError }: { p: ProposalView; onDone: () => void; onError: (m: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [action, setAction] = useState(p.action);
  const [target, setTarget] = useState(p.target ?? "");
  const [busy, setBusy] = useState(false);
  const group = isSession(p);
  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
      onDone();
    } catch (e) {
      onError(msg(e));
      setBusy(false);
    }
  };
  const accept = () => run(() => api.acceptProposal(p.id, editing ? { action, target: NEEDS_TARGET.includes(action) ? target.trim() : null } : {}));
  return (
    <div className="sortr" data-id={p.id}>
      <div className="sl1">
        <b>{group ? (p.group_key ?? t("group")) : p.topic}</b>
        {group && <span className="tag">{sessionLabel(p)}</span>}
        {group && <span className="tag act">{title(p.action)}</span>}
        {p.target && !editing && <span className="tag">{p.target}</span>}
      </div>
      <div className="why">{p.reason}</div>
      {editing && (
        <div className="edit">
          <select aria-label={t("Action")} value={action} onChange={(e) => setAction(e.target.value)}>
            {actionsFor(p).map((a) => (
              <option key={a} value={a}>
                {title(a)}
              </option>
            ))}
          </select>
          {NEEDS_TARGET.includes(action) && <input aria-label={t("Target")} placeholder={t("Target")} value={target} onChange={(e) => setTarget(e.target.value)} />}
        </div>
      )}
      <div className="acts">
        <Btn small variant="primary" disabled={busy || !canAccept(editing ? action : p.action, editing ? target : (p.target ?? ""))} loading={busy} data-act="accept" onClick={() => void accept()}>
          {t("Accept")}
        </Btn>
        <LinkBtn onClick={() => setEditing(!editing)}>{editing ? t("Cancel edit") : t("Edit")}</LinkBtn>
        <Btn small variant="ghost" disabled={busy} data-act="refuse" onClick={() => void run(() => api.refuseProposal(p.id))}>
          {t("Refuse")}
        </Btn>
      </div>
    </div>
  );
}

function AcceptAllPreview({ lines, busy, onApply, onCancel }: { lines: AcceptAllLine[]; busy: boolean; onApply: () => void; onCancel: () => void }) {
  const { ok, later, failed } = previewLines(lines);
  const li = (l: AcceptAllLine) => (
    <li key={l.proposal_id} data-proposal={l.proposal_id}>
      <b>{title(l.action)}</b> {l.target ?? ""} <span className="why">{told(l.said, l.result)}</span>
    </li>
  );
  return (
    <div className="preview" id="acceptPreview">
      <div className="sorth">
        <h3>{t("Accept all, dry run")}</h3>
        <span className="why">{tn(lines.length, "{n} proposals##count", "{n} proposals##count")}</span>
      </div>
      {ok.length > 0 && <ul className="okl">{ok.map(li)}</ul>}
      {later.length > 0 && (
        <>
          <p className="note">{t("These attach to a topic that an earlier new topic line creates. A dry run cannot see it, so they show as failed here and are tried in order when applied.")}</p>
          <ul>{later.map(li)}</ul>
        </>
      )}
      {failed.length > 0 && (
        <>
          <p className="note bad">{t("These would fail and stay pending.")}</p>
          <ul className="badl">{failed.map(li)}</ul>
        </>
      )}
      <div className="acts">
        <Btn small variant="primary" data-act="accept-all-apply" loading={busy} disabled={!ok.length && !later.length} onClick={onApply}>
          {t("Apply {n}", { n: ok.length + later.length })}
        </Btn>
        <Btn small variant="ghost" data-act="accept-all-cancel" onClick={onCancel}>
          {t("Cancel")}
        </Btn>
      </div>
    </div>
  );
}

function Applied({ onChanged }: { onChanged: () => void }) {
  const [list, setList] = useState<AppliedView[] | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(() => {
    api
      .listApplied()
      .then(setList)
      .catch((e: unknown) => setError(msg(e)));
  }, []);
  useEffect(load, [load]);
  const now = Date.now();
  return (
    <div id="appliedList">
      {error && <p className="note bad">{error}</p>}
      {list && !list.length && <p className="note">{t("Nothing applied yet.")}</p>}
      {list?.map((a) => (
        <div className={`sortr applied${a.undone ? " undone" : ""}`} key={a.id} data-applied={a.id}>
          <div className="sl1">
            <b>{told(a.said, a.summary)}</b>
            <span className="tag">{a.actor}</span>
            {a.topic && <span className="tag">{a.topic}</span>}
            <span className="age">{whenLabel(a.applied, now)}</span>
          </div>
          {canUndo(a) ? (
            <UndoControl
              id={a.id}
              onDone={() => {
                load();
                onChanged();
              }}
            />
          ) : (
            <span className="why">{t("undone {when}", { when: whenLabel(a.undone ?? 0, now) })}</span>
          )}
        </div>
      ))}
    </div>
  );
}

export function Sort() {
  const [tab, setTab] = useState<Tab>(() => getState().sortTab);
  const [list, setList] = useState<ProposalView[] | null>(null);
  const [note, setNote] = useState("");
  const [preview, setPreview] = useState<AcceptAllLine[] | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(() => {
    api
      .listProposals("pending")
      .then(setList)
      .catch((e: unknown) => setNote(msg(e)));
  }, []);
  useEffect(load, [load]);
  const done = () => {
    load();
    void refresh();
  };
  const propose = async () => {
    setNote("");
    try {
      await api.proposeSort();
      setNote(t("Looking at your topics, proposals appear here"));
    } catch (e) {
      setNote(e instanceof api.ApiError && e.status === 409 ? t("A run is still going") : msg(e));
    }
  };
  const proposeSessions = async () => {
    setNote("");
    try {
      await api.proposeSessions();
      setNote(t("Looking at unsorted sessions, proposals appear here"));
    } catch (e) {
      setNote(e instanceof api.ApiError && e.status === 409 ? t("A run is still going") : e instanceof api.ApiError && e.status === 400 ? t("No unsorted sessions") : msg(e));
    }
  };
  const acceptGroup = async (items: ProposalView[]) => {
    for (const p of items) {
      try {
        await api.acceptProposal(p.id, {});
      } catch (e) {
        setNote(`${p.topic}: ${msg(e)}`);
      }
    }
    done();
  };
  const dryRun = async () => {
    setNote("");
    setBusy(true);
    try {
      setPreview(await api.acceptAll(true));
    } catch (e) {
      setNote(msg(e));
    }
    setBusy(false);
  };
  const applyAll = async () => {
    setBusy(true);
    try {
      const lines = await api.acceptAll(false);
      const failed = lines.filter((l) => l.result.startsWith("failed")).length;
      const counts = { n: lines.length - failed, total: lines.length };
      setNote(failed ? t("Applied {n} of {total}, {failed} failed. Undo is in Applied.", { ...counts, failed }) : t("Applied {n} of {total}. Undo is in Applied.", counts));
      setPreview(null);
      done();
    } catch (e) {
      setNote(msg(e));
    }
    setBusy(false);
  };
  const groups = groupProposals(list ?? []);
  const sessions = sessionProposals(list ?? []);
  const empty = list !== null && !groups.length && !sessions.length;
  return (
    <section className="view page" id="v-sort">
      <div className="pin">
        <div className="phead">
          <div className="sorth">
            <IconBtn id="sortBack" aria-label={t("Back")} onClick={() => set({ view: "chat" })}>
              <IconLeft />
            </IconBtn>
            <h2>{t("Sort")}</h2>
          </div>
          <div className="seg" role="group" aria-label={t("Sort view")}>
            <button id="tabProposals" aria-pressed={tab === "proposals"} onClick={() => setTab("proposals")}>
              {t("Proposals")}
            </button>
            <button id="tabApplied" aria-pressed={tab === "applied"} onClick={() => setTab("applied")}>
              {t("Applied##tab")}
            </button>
          </div>
        </div>
        {note && <p className="note">{note}</p>}
        {tab === "applied" ? (
          <Applied onChanged={() => void refresh()} />
        ) : (
          <>
            <div className="acts sortbar">
              <Btn small data-act="propose" onClick={() => void propose()}>
                {t("Propose")}
              </Btn>
              <Btn small data-act="propose-sessions" onClick={() => void proposeSessions()}>
                {t("Propose sessions")}
              </Btn>
              <Btn small variant="primary" id="acceptAllRun" data-act="accept-all-run" loading={busy && !preview} disabled={empty || list === null} onClick={() => void dryRun()}>
                {t("Accept all")}
              </Btn>
            </div>
            {preview && <AcceptAllPreview lines={preview} busy={busy} onApply={() => void applyAll()} onCancel={() => setPreview(null)} />}
            {empty && <p className="note">{t("Nothing to sort.")}</p>}
            {groups.map((g) => (
              <div className="sortg" key={g.action} data-group={g.action}>
                <div className="sorth">
                  <h3>{title(g.action)}</h3>
                  <Btn small data-act="accept-all" onClick={() => void acceptGroup(g.items)}>
                    {t("Accept all ({n})", { n: g.items.length })}
                  </Btn>
                </div>
                {g.items.map((p) => (
                  <Row key={p.id} p={p} onDone={done} onError={setNote} />
                ))}
              </div>
            ))}
            {sessions.length > 0 && (
              <div className="sortg" data-group="sessions">
                <div className="sorth">
                  <h3>{t("Sessions")}</h3>
                </div>
                {sessions.map((p) => (
                  <Row key={p.id} p={p} onDone={done} onError={setNote} />
                ))}
              </div>
            )}
          </>
        )}
      </div>
    </section>
  );
}
