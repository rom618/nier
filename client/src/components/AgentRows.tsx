import { useState } from "react";
import type { SubAgent } from "../api/types";
import { activeOf, agentTimeTitle, answeredBy, elapsedOf, runs, type AgentNode } from "../logic/agentTree";
import { engineLabel } from "../logic/engines";
import { agentTokensTitle, fmtS, tok } from "../logic/format";
import { stopAgent } from "../store/actions";
import { set, useStore } from "../store/store";
import { Btn, Ind } from "./Primitives";

const MARKS = { queued: "queued", running: "working", done: "ok", failed: "fail", stopped: "stop" } as const;

export const markOf = (a: SubAgent) => MARKS[a.state];

export const openAgent = (id: string) => set({ agSel: id, agPhone: false });

function Tokens({ a }: { a: SubAgent }) {
  return a.tokens ? (
    <span className="agtok" title={agentTokensTitle(a)}>
      {tok(a.tokens)}
    </span>
  ) : null;
}

export function AgentMeta({ a, now }: { a: SubAgent; now: number }) {
  const engines = useStore((s) => s.engines);
  const other = answeredBy(a);
  return (
    <>
      {(a.state === "failed" || a.state === "stopped" || a.state === "queued") && `${a.state} \u00b7 `}
      {a.engine ? `${engineLabel(engines, a.engine)} \u00b7 ` : ""}
      {a.model}
      {other && `, answered by ${other}`}
      {a.state !== "queued" && ` \u00b7 active ${fmtS(activeOf(a, now))}`}
      {a.tokens ? (
        <>
          {" \u00b7 "}
          <Tokens a={a} />
        </>
      ) : null}
    </>
  );
}

export function useCanStop(a: SubAgent): boolean {
  const readOnly = useStore((s) => s.readOnly);
  const limitedPhone = useStore((s) => s.phone);
  return !!a.can_stop && !readOnly && !limitedPhone;
}

export function StopBtn({ a, square }: { a: SubAgent; square?: boolean }) {
  const [busy, setBusy] = useState(false);
  const stop = () => {
    setBusy(true);
    void stopAgent(a.id).finally(() => setBusy(false));
  };
  return (
    <Btn small className={`agstop${square ? " icononly" : ""}`} aria-label={square ? `Stop ${a.desc}` : undefined} title="Stop this sub-agent. It can be continued later." disabled={busy} onClick={stop}>
      <b aria-hidden="true">{"\u25a0"}</b>
      {!square && "Stop"}
    </Btn>
  );
}

function ShellRow({ a, now }: { a: SubAgent; now: number }) {
  return (
    <div className="agr shell" data-shell={a.id}>
      <Ind mark={markOf(a)} />
      <span className="agt">
        <span className="agn">{a.desc}</span>
        <span className="agm">
          {a.state}, {fmtS(elapsedOf(a, now))}
        </span>
      </span>
    </div>
  );
}

function AgentRow({ a, now }: { a: SubAgent; now: number }) {
  const canStop = useCanStop(a);
  if (a.kind === "shell") return <ShellRow a={a} now={now} />;
  const row = (
    <button className="agr" data-ag={a.id} title={agentTimeTitle(a, now)} onClick={() => openAgent(a.id)}>
      <Ind mark={markOf(a)} />
      <span className="agt">
        <span className="agn">{a.desc}</span>
        <span className="agm">
          <AgentMeta a={a} now={now} />
        </span>
        {a.reason && <span className="agm agwait">{a.reason}</span>}
      </span>
    </button>
  );
  if (!canStop) return row;
  return (
    <div className="agline">
      {row}
      <StopBtn a={a} square />
    </div>
  );
}

function AgentChip({ node, open, toggle }: { node: AgentNode; open: boolean; toggle: () => void }) {
  const count = node.children.length;
  const running = node.children.some(runs);
  const label = `${count} sub-agent${count === 1 ? "" : "s"}${running ? ", running" : ""}`;
  return (
    <button
      type="button"
      className="agchip"
      aria-expanded={open}
      aria-label={label}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        toggle();
      }}
    >
      {running && <i className="spin" />}
      {count} {open ? "\u25BE" : "\u25B8"}
    </button>
  );
}

export function AgentEntry({ node, now }: { node: AgentNode; now: number }) {
  const [open, setOpen] = useState(false);
  if (!node.children.length) return <AgentRow a={node.a} now={now} />;
  return (
    <div className="agfam">
      <div className="agline">
        <AgentRow a={node.a} now={now} />
        <AgentChip node={node} open={open} toggle={() => setOpen(!open)} />
      </div>
      {open && <AgentTable nodes={node.children} now={now} />}
    </div>
  );
}

function AgentLine({ node, now }: { node: AgentNode; now: number }) {
  const [open, setOpen] = useState(false);
  const a = node.a;
  return (
    <>
      <tr data-ag={a.id} title={agentTimeTitle(a, now)} onClick={() => openAgent(a.id)}>
        <td>
          <button type="button" className="agdesc">
            {a.desc}
          </button>
          {node.children.length > 0 && <AgentChip node={node} open={open} toggle={() => setOpen(!open)} />}
        </td>
        <td>{a.model}</td>
        <td className="agtime">
          <span>{fmtS(activeOf(a, now))}</span>
          <span>{fmtS(elapsedOf(a, now))}</span>
        </td>
        <td>
          <span role="img" aria-label={a.state} title={a.state}>
            <Ind mark={markOf(a)} />
          </span>
          {(a.state === "failed" || a.state === "stopped") && <span className="agword">{a.state}</span>}
        </td>
        <td>
          <Tokens a={a} />
        </td>
      </tr>
      {open && (
        <tr className="agsub">
          <td colSpan={5}>
            <AgentTable nodes={node.children} now={now} />
          </td>
        </tr>
      )}
    </>
  );
}

export function AgentTable({ nodes, now }: { nodes: AgentNode[]; now: number }) {
  return (
    <div className="agbox">
      <table className="agtbl">
        <thead>
          <tr>
            <th>Description</th>
            <th>Model</th>
            <th>
              Active / <br />
              elapsed
            </th>
            <th>Status</th>
            <th>Tokens</th>
          </tr>
        </thead>
        <tbody>
          {nodes.map((n) => (
            <AgentLine key={n.a.id} node={n} now={now} />
          ))}
        </tbody>
      </table>
    </div>
  );
}
