import type { SubAgent } from "../api/types";
import { agentReason, agentTimeTitle } from "../logic/agentTree";
import { StopBtn, AgentMeta, AGENT_STATE, markOf, useCanStop } from "./AgentRows";
import { Ind } from "./Primitives";
import { type PlainKey, t } from "../lang";

const ACCESS: Record<string, PlainKey> = {
  read: "Read: changes no file",
  work: "Work: writes in the topic\u2019s folders only",
  full: "Full: as this conversation",
};

function Why({ a }: { a: SubAgent }) {
  if (a.state === "failed") return <div className="agwhy fail">{a.reason ? t("Failed: {reason}", { reason: agentReason(a.reason) }) : t("Failed.")}</div>;
  if (a.state === "stopped") return <div className="agwhy">{a.turns ? t("Stopped. Ask the agent to continue it: it keeps what it has seen.") : t("Stopped before it started.")}</div>;
  if (a.state !== "queued" || !a.reason) return null;
  const why = agentReason(a.reason);
  return <div className="agwhy">{t("{reason}. It starts by itself.", { reason: `${why[0].toUpperCase()}${why.slice(1)}` })}</div>;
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
            {(a.state === "running" || a.state === "done") && `${t(AGENT_STATE[a.state])} \u00b7 `}
            <AgentMeta a={a} now={now} />
          </span>
        </div>
        {canStop && <StopBtn a={a} />}
      </div>
      <b>{a.desc}</b>
      <Why a={a} />
      <dl className="agfacts">
        <dt>{t("Engine")}</dt>
        <dd>{engine}</dd>
        <dt>{t("Model")}</dt>
        <dd>
          {a.model}
          {a.answered_by && a.answered_by !== a.model && t(" \u00b7 answered by {model}", { model: a.answered_by })}
        </dd>
        <dt>{t("Access")}</dt>
        <dd>
          {a.managed_profile ? t("{engine}\u2019s managed profile \"{profile}\"", { engine, profile: a.managed_profile }) : a.access! in ACCESS ? t(ACCESS[a.access!]) : a.access}
          {a.network != null && ` \u00b7 ${a.network ? t("network on") : t("no network")}`}
        </dd>
        <dt>{t("Folder")}</dt>
        <dd>
          <code>{a.folder}</code>
        </dd>
        {a.agreed_words && (
          <>
            <dt>{t("You agreed")}</dt>
            <dd title={t("Your words, typed or chosen in this conversation, that let the agent use another family of models.")}>{`\u201c${a.agreed_words}\u201d`}</dd>
          </>
        )}
      </dl>
    </>
  );
}
