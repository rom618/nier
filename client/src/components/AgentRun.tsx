import type { SubAgent } from "../api/types";
import { agentTimeTitle } from "../logic/agentTree";
import { StopBtn, AgentMeta, markOf, useCanStop } from "./AgentRows";
import { Ind } from "./Primitives";

const ACCESS: Record<string, string> = {
  read: "Read: changes no file",
  work: "Work: writes in the topic\u2019s folders only",
  full: "Full: as this conversation",
};

function Why({ a }: { a: SubAgent }) {
  if (a.state === "failed") return <div className="agwhy fail">{a.reason ? `Failed: ${a.reason}` : "Failed."}</div>;
  if (a.state === "stopped") return <div className="agwhy">{a.turns ? "Stopped. Ask the agent to continue it: it keeps what it has seen." : "Stopped before it started."}</div>;
  if (a.state !== "queued" || !a.reason) return null;
  return <div className="agwhy">{`${a.reason[0].toUpperCase()}${a.reason.slice(1)}. It starts by itself.`}</div>;
}

/** The head of the page of a sub-agent Nier started: state, Stop, why, and what it runs with. */
export function RunHead({ a, now, engine }: { a: SubAgent; now: number; engine: string }) {
  const canStop = useCanStop(a);
  return (
    <>
      <div className="aghead">
        <div className="agmeta" title={agentTimeTitle(a, now)}>
          <Ind mark={markOf(a)} />
          <span>
            {(a.state === "running" || a.state === "done") && `${a.state} \u00b7 `}
            <AgentMeta a={a} now={now} />
          </span>
        </div>
        {canStop && <StopBtn a={a} />}
      </div>
      <b>{a.desc}</b>
      <Why a={a} />
      <dl className="agfacts">
        <dt>Engine</dt>
        <dd>{engine}</dd>
        <dt>Model</dt>
        <dd>
          {a.model}
          {a.answered_by && a.answered_by !== a.model && ` \u00b7 answered by ${a.answered_by}`}
        </dd>
        <dt>Access</dt>
        <dd>
          {a.managed_profile ? `${engine}\u2019s managed profile "${a.managed_profile}"` : (ACCESS[a.access!] ?? a.access)}
          {a.network != null && ` \u00b7 ${a.network ? "network on" : "no network"}`}
        </dd>
        <dt>Folder</dt>
        <dd>
          <code>{a.folder}</code>
        </dd>
        {a.agreed_words && (
          <>
            <dt>You agreed</dt>
            <dd title="Your words, typed or chosen in this conversation, that let the agent use another family of models.">{`\u201c${a.agreed_words}\u201d`}</dd>
          </>
        )}
      </dl>
    </>
  );
}
