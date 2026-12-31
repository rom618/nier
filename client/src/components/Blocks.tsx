import { Fragment, memo, useEffect, useMemo, useState } from "react";
import { type Block, type ToolLine, answersSummary, appTooltip, failedStamp, lastBlockOfItem, resultsSummary } from "../logic/events";
import { RunAgain } from "./RunAgain";
import { editFailed, openTarget, openThread, resumeFullContext, retrySend } from "../store/actions";
import { useCaps } from "../store/selectors";
import { canResume, lastSwapKey, resumeLabel, swapLine } from "../logic/engines";
import { eventIdOfKey } from "../logic/split";
import { Btn, LinkBtn } from "./Primitives";
import { set, useStore } from "../store/store";
import { Md } from "./Md";
import { MsgMenu } from "./MsgMenu";
import { ImageStrip } from "./Images";
import { imagePaths, splitImages } from "../logic/images";
import { findThread } from "../logic/threads";
import { blockKeyOf, hitPlace } from "../logic/searchAll";
import { visitedSince } from "../logic/sent";
import type { OpenTarget, ShellOutputBody } from "../api/types";
import { known, t, tn, told } from "../lang";
import { resultSummary } from "../api/adapt";
import { outageText } from "../logic/disk";

function OpenChip({ text, open, at, thread }: { text: string; open: OpenTarget; at: number; thread: number | null }) {
  const visited = useStore((s) => visitedSince(s.topics.find((t) => t.id === open.topic_id), thread, at));
  const label = t("Open {name}", { name: hitPlace({ topic_name: open.topic, thread_title: open.thread ?? null }) });
  return (
    <div className="chip opens">
      <span>{text}</span>
      {!visited && (
        <Btn small data-act="open-topic" title={label} onClick={() => void openTarget(open)}>
          <span>{label}</span>
        </Btn>
      )}
    </div>
  );
}

function ToolRow({ line, open, onToggle, detail }: { line: ToolLine; open: boolean; onToggle: () => void; detail: boolean }) {
  const r = line.result;
  const shown = open || detail;
  return (
    <li className={shown ? "open" : ""}>
      <button className="trl" onClick={onToggle}>
        <span className="tg">{r ? r.ok ? <span className="okc">{"\u2713"}</span> : <span className="bad">{"\u2715"}</span> : <i className="spin" />}</span>
        <span className="tnm">{line.call.name}</span>
        <span className="targ">{line.call.arg}</span>
        <span className="tres">{r ? (r.counted ? resultSummary(r.out) : r.res) : ""}</span>
      </button>
      <pre className="to">{r?.out ?? ""}</pre>
    </li>
  );
}

const SHELL_FOLD_LINES = 20;

function ShellOut({ output }: { output: ShellOutputBody }) {
  const [all, setAll] = useState(false);
  const stdout = output.stdout.replace(/\s+$/, "");
  const stderr = output.stderr.replace(/\s+$/, "");
  const lines = (stdout ? stdout.split("\n").length : 0) + (stderr ? stderr.split("\n").length : 0);
  const folded = lines > SHELL_FOLD_LINES && !all;
  return (
    <div className="shout">
      {output.cwd && (
        <div className="shcwd" title={t("Folder the command ran in")}>
          {t("in {folder}", { folder: output.cwd })}
        </div>
      )}
      <div className={`shbody${folded ? " fold" : ""}`}>
        {stdout && <pre className="shso">{stdout}</pre>}
        {stderr && <pre className="shse">{stderr}</pre>}
        {!stdout && !stderr && <div className="shnone">{t("(no output)")}</div>}
      </div>
      {lines > SHELL_FOLD_LINES && (
        <LinkBtn className="shmore" onClick={() => setAll(!all)}>
          {all ? t("Show less") : t("Show all {n} lines", { n: lines })}
        </LinkBtn>
      )}
    </div>
  );
}

function SwapMarker({ block, thread, engine }: { block: Extract<Block, { type: "marker" }>; thread: number | null; engine: string | undefined }) {
  const caps = useCaps();
  return (
    <div className="marker" data-kind="swap">
      <span>{swapLine(block.text, block.ts)}</span>
      {thread !== null && canResume(caps, block.sessionId, block.engine, engine) && (
        <LinkBtn data-act="resume-full" onClick={() => void resumeFullContext(thread)}>
          {resumeLabel(block.tokens)}
        </LinkBtn>
      )}
    </div>
  );
}

function ToolsBlock({ tools, detail }: { tools: ToolLine[]; detail: boolean }) {
  const [openIds, setOpen] = useState<Record<string, boolean>>({});
  const agents = tools.filter((x) => x.call.agent).length;
  const cmds = tools.length - agents;
  const label = agents ? tn(cmds, "ran {n} command, {agents} sub-agents", "ran {n} commands, {agents} sub-agents", { agents }) : tn(cmds, "ran {n} command", "ran {n} commands");
  return (
    <details className="tools" open={detail || undefined} key={String(detail)}>
      <summary>{label}</summary>
      <ul>
        {tools.map((x) => (
          <ToolRow
            key={x.call.call_id}
            line={x}
            detail={detail}
            open={!!openIds[x.call.call_id]}
            onToggle={() => setOpen((o) => ({ ...o, [x.call.call_id]: !o[x.call.call_id] }))}
          />
        ))}
      </ul>
    </details>
  );
}

function FlowBlock({ block, again }: { block: Extract<Block, { type: "flow" }>; again: boolean }) {
  const detail = useStore((s) => s.detail);
  const sudo = useStore((s) => s.items.find((i) => i.id === block.itemId)?.sudo ?? false);
  const st = block.state === "pending" ? t("pending") : t("sent");
  if (block.fail) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <div className="fh bad">
          <span className="bad">{"\u2715"}</span> {known(block.line)} <span className="fst">{st}</span>
        </div>
        <pre className="out bad">{block.log.slice(-3).join("\n")}</pre>
        {again && <RunAgain id={block.itemId} sudo={sudo} />}
      </div>
    );
  }
  if (block.log.length) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <details className="logd" open={detail || undefined} key={String(detail)}>
          <summary>
            <span className="okc">{"\u2713"}</span> {known(block.line)} <span className="fst">{st}</span>
          </summary>
          <pre>{block.log.join("\n")}</pre>
        </details>
      </div>
    );
  }
  return (
    <div className="fl" data-fid={block.itemId}>
      <div className="fh">
        <span className="okc">{"\u2713"}</span> {known(block.line)} <span className="fst">{st}</span>
      </div>
    </div>
  );
}

function LateStamp({ kind }: { kind: "sending" | "queued" }) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), 1000);
    return () => clearTimeout(timer);
  }, []);
  return late ? <div className={`stamp ${kind}`}>{t(kind)}</div> : null;
}

function FailedStamp({ error, onRetry, onEdit }: { error: string | undefined; onRetry: () => void; onEdit?: () => void }) {
  return (
    <div className="stamp failed" role="alert">
      <span>{failedStamp(error)}</span>
      <button className="retry" onClick={onRetry}>
        {error?.startsWith("not delivered") ? t("Resend") : t("Retry")}
      </button>
      {onEdit && (
        <button className="editsend" onClick={onEdit}>
          {t("Edit")}
        </button>
      )}
    </div>
  );
}

export const Blocks = memo(function Blocks({
  blocks,
  detail,
  waiting,
  threadId,
}: {
  blocks: Block[];
  detail: boolean;
  waiting?: Set<string>;
  threadId?: number;
}) {
  const nextUser: (number | null)[] = [];
  let after: number | null = null;
  for (let i = blocks.length - 1; i >= 0; i--) {
    nextUser[i] = after;
    const b = blocks[i];
    if ((b.type === "user" && !b.shell) || b.type === "app") if (b.id > 0 && b.delivery !== "failed") after = b.id;
  }
  const menus = threadId !== undefined;
  const lastOfItem = lastBlockOfItem(blocks);
  const lastSwap = lastSwapKey(blocks);
  const threadEngine = useStore((s) => (s.current === null ? undefined : findThread(s.topics, s.current)?.thread.engine));
  const splitAt = (event: number | null) => (event !== null && topic !== null && threadId !== undefined ? { topic, thread: threadId, event } : null);
  const topic = useStore((s) => (s.current === null ? null : (findThread(s.topics, s.current)?.topic.id ?? null)));
  const topicRec = useStore((s) => (s.current === null ? null : (findThread(s.topics, s.current)?.topic ?? null)));
  const areas = useMemo(() => (topicRec ? { folder: topicRec.folder, scratch: topicRec.scratch, home: topicRec.home } : null), [topicRec?.folder, topicRec?.scratch, topicRec?.home]);
  const jumpEvent = useStore((s) => s.jump?.event ?? null);
  const hitKey = jumpEvent === null ? null : blockKeyOf(blocks, jumpEvent);
  useEffect(() => {
    const el = hitKey ? document.querySelector(`[data-key="${hitKey}"]`) : null;
    if (!el) return;
    el.scrollIntoView({ block: "center" });
    // tells the thread at once that it left the bottom, before a re-render sticks it back down
    document.getElementById("thread")?.dispatchEvent(new Event("scroll"));
  }, [hitKey]);
  const hitCls = (key: string) => (key === hitKey ? " jumped" : "");
  const [sel, setSel] = useState<string | null>(null);
  const pick = (key: string) => (e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest("a,button,summary,input,textarea")) return;
    setSel((cur) => (cur === key ? null : key));
  };
  const selCls = (key: string) => (menus && sel === key ? " sel" : "");
  return (
    <>
      {blocks.map((b, bi) => {
        switch (b.type) {
          case "day":
            return (
              <div className="day" key={b.key}>
                {b.label}
              </div>
            );
          case "user":
            return (
              <div className={`msg user${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} data-seq={b.seq} onClick={menus ? pick(b.key) : undefined}>
                <div className="urow">
                  {menus && <MsgMenu text={b.text} user={!b.shell} rewindId={b.id > 0 && !b.shell && b.delivery !== "failed" ? b.id : null} split={splitAt(b.id > 0 ? b.id : null)} />}
                  <div className={`bubble${b.shell ? " sh" : ""}`}>
                    {b.shell
                      ? `! ${b.text}`
                      : splitImages(b.text, areas).map((p, i) =>
                          p.kind === "text" ? (
                            p.text
                          ) : (
                            <button
                              key={i}
                              className="imgchip"
                              title={p.path}
                              onClick={(e) => {
                                e.stopPropagation();
                                if (topic !== null) set({ lightbox: { topic, paths: imagePaths(b.text, areas), index: p.index } });
                              }}
                            >
                              {t("Image {n}", { n: p.index + 1 })}
                            </button>
                          ),
                        )}
                  </div>
                </div>
                {!b.shell && <ImageStrip topic={topic} paths={imagePaths(b.text, areas)} />}
                {b.output && <ShellOut output={b.output} />}
                {b.delivery === "failed" ? (
                  <FailedStamp error={b.error} onRetry={() => threadId !== undefined && retrySend(threadId, b.id)} onEdit={() => threadId !== undefined && editFailed(threadId, b.id)} />
                ) : waiting?.has(b.key) ? (
                  <div className="stamp">{t("queued, sent when the agent finishes")}</div>
                ) : (
                  b.delivery === "sending" ? <LateStamp kind="sending" /> : b.delivery === "queued" ? <LateStamp kind="queued" /> : null
                )}
              </div>
            );
          case "app": {
            const open = detail || b.key === hitKey;
            return (
              <div className={`msg fromapp${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} data-seq={b.seq} onClick={menus ? pick(b.key) : undefined}>
                {menus && <MsgMenu text={b.text} user={false} app rewindId={b.id > 0 && b.delivery !== "failed" ? b.id : null} split={splitAt(b.id > 0 ? b.id : null)} />}
                <details className="sent appmsg" open={open || undefined} key={String(open)}>
                  <summary title={appTooltip(b.from)}>
                    <span className="lead">{b.label.link ? `${b.label.lead} ` : b.label.lead}</span>
                    {b.label.link && (
                      <LinkBtn
                        className="applink"
                        title={t("Open that conversation")}
                        onClick={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                          void openThread(b.label.link!.thread);
                        }}
                      >
                        {b.label.link.text}
                      </LinkBtn>
                    )}
                  </summary>
                  <div className="appbody">
                    <Md source={b.text} />
                  </div>
                </details>
                {b.delivery === "failed" ? (
                  <FailedStamp error={b.error} onRetry={() => threadId !== undefined && retrySend(threadId, b.id)} />
                ) : b.delivery === "sending" ? (
                  <LateStamp kind="sending" />
                ) : b.delivery === "queued" ? (
                  <LateStamp kind="queued" />
                ) : null}
              </div>
            );
          }
          case "agent":
            return (
              <div className={`msg agent${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} onClick={menus ? pick(b.key) : undefined}>
                {menus && (
                  <MsgMenu
                    text={b.parts.flatMap((p) => (p.kind === "text" ? [p.text] : [])).join("\n\n")}
                    user={false}
                    rewindId={nextUser[bi]}
                    split={splitAt(eventIdOfKey(b.key))}
                  />
                )}
                {b.parts.map((p, i) =>
                  p.kind === "text" ? <Md key={i} source={p.text} /> : <ToolsBlock key={i} tools={p.tools} detail={detail} />,
                )}
                <ImageStrip topic={topic} paths={imagePaths(b.parts.flatMap((p) => (p.kind === "text" ? [p.text] : [])).join("\n"), areas)} />
              </div>
            );
          case "shell":
            return (
              <div className="msg user" key={b.key}>
                <ShellOut output={b.output} />
              </div>
            );
          case "answer":
            return (
              <details className="sent" key={b.key} open={detail || undefined}>
                <summary title={t("Sent by the Nier app with your answers")}>
                  <span className="lead">{answersSummary(b.answers)}</span>
                </summary>
                <div className="answers">
                  {b.answers.map((a) => (
                    <Fragment key={a.id}>
                      <div className="chip answer" title={a.question ?? undefined}>
                        <span className="okc">{"\u2713"}</span>
                        {a.question && <span className="q">{a.question}</span>}
                        <b>{a.answer}</b>
                        <span className="age">{t("sent")}</span>
                      </div>
                      {a.also && <div className="chip answer also">{t("Also:")} {a.also}</div>}
                    </Fragment>
                  ))}
                </div>
              </details>
            );
          case "chip":
            if (b.open) return <OpenChip key={b.key} text={b.text} open={b.open} at={b.ts} thread={threadId ?? null} />;
            return (
              <div className="chip" key={b.key}>
                {b.text} {b.link && <a href="#">{b.link}</a>}
              </div>
            );
          case "note":
            return (
              <div className="msg fromapp" key={b.key} data-key={b.key}>
                <details className="sent appmsg" open={detail || undefined}>
                  <summary>
                    <span className="lead">{t("Note from Chat, for your information: {line}", { line: b.text.split("\n")[0] })}</span>
                  </summary>
                  <div className="appbody">
                    <Md source={b.text} />
                  </div>
                </details>
              </div>
            );
          case "results":
            return (
              <Fragment key={b.key}>
                <details className="sent" open={detail || undefined}>
                  <summary>
                    <span className="lead">{resultsSummary(b.items.length)}</span>
                  </summary>
                  <ul>
                    {b.items.map((i) => (
                      <li key={i.id}>{told(i.said, i.line)}</li>
                    ))}
                    {b.also && <li className="also">{t("Also:")} {b.also}</li>}
                  </ul>
                </details>
                {b.items
                  .filter((i) => i.script_failed && lastOfItem.get(i.id) === b.key)
                  .map((i) => (
                    <div className="fl" data-fid={i.id} key={i.id}>
                      <div className="fh bad">
                        <span className="bad">{"\u2715"}</span> {told(i.said, i.line)}
                      </div>
                      <RunAgain id={i.id} sudo={!!i.sudo} />
                    </div>
                  ))}
              </Fragment>
            );
          case "system":
            return (
              <div className="sysline state" key={b.key}>
                {b.outage ? outageText(b.outage.from, b.outage.to) : told(b.said, known(b.text))}
              </div>
            );
          case "marker":
            if (b.kind === "swap") return <SwapMarker key={b.key} block={b} thread={threadId !== undefined && b.key === lastSwap ? threadId : null} engine={threadEngine} />;
            return (
              <div className="marker" data-kind={b.kind} key={b.key}>
                <span>{told(b.said, known(b.text))}</span>
              </div>
            );
          case "flow":
            return <FlowBlock key={b.key} block={b} again={lastOfItem.get(b.itemId) === b.key} />;
        }
      })}
    </>
  );
});
