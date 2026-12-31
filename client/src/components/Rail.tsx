import { useState } from "react";
import type { Item } from "../api/types";
import { forPerson } from "../logic/closed";
import { answerText, chipText, planSendBlocking, planSendQueued, queued, sortLater, waitingToSend } from "../logic/outbox";
import { findThread } from "../logic/threads";
import { walkQueue } from "../logic/walk";
import { currentTopicId } from "../store/selectors";
import { openTopic, openWalk, sendQueued, sendTopic, setRail } from "../store/actions";
import { set, useStore } from "../store/store";
import { ClosedLink, ClosedList } from "./ClosedList";
import { IconRight } from "./Icon";
import { ItemRow } from "./ItemRow";
import { Btn, IconBtn, LinkBtn, useMobile, useNow } from "./Primitives";
import { type PlainKey, t as tr, tn as trn } from "../lang";

export function OutboxLine({ topic }: { topic: number }) {
  const items = useStore((s) => s.items);
  const picks = useStore((s) => s.picks);
  const open = useStore((s) => !!s.obOpen[topic]);
  const q = queued(items, picks, topic);
  if (!q.length) return null;
  return (
    <>
      <span>
        {trn(q.length, "{n} answer go with your next message", "{n} answers go with your next message")}
      </span>{" "}
      {"\u00b7"}{" "}
      <LinkBtn data-act="obreview" onClick={() => set((s) => ({ obOpen: { ...s.obOpen, [topic]: !s.obOpen[topic] } }))}>
        {tr("Review##answers")}
      </LinkBtn>{" "}
      {"\u00b7"}{" "}
      <LinkBtn data-act="obsend" onClick={() => void sendQueued(topic)}>
        {tr("Send now")}
      </LinkBtn>
      {open && (
        <ul className="obl">
          {q.map((t) => (
            <li key={t.id}>{chipText(t, picks[t.id])}</li>
          ))}
        </ul>
      )}
    </>
  );
}

export function Outbox() {
  const topic = useStore(currentTopicId);
  const items = useStore((s) => s.items);
  const picks = useStore((s) => s.picks);
  const waiting = items.filter((t) => t.topic_id === topic && waitingToSend(t));
  if (topic === null || (!queued(items, picks, topic).length && !waiting.length)) return null;
  return (
    <div className="outbox" id="outbox">
      {waiting.length > 0 && (
        <div data-waiting title={tr("Nier has the answer and sends it as soon as the agent can take it")}>
          {trn(waiting.length, "{n} answer waiting to be sent", "{n} answers waiting to be sent")}
          <ul className="obl">
            {waiting.map((t) => (
              <li key={t.id}>
                {answerText(t)}: {t.short || t.text}
              </li>
            ))}
          </ul>
        </div>
      )}
      <OutboxLine topic={topic} />
    </div>
  );
}

export function Rail() {
  const topics = useStore((s) => s.topics);
  const items = useStore((s) => s.items);
  const picks = useStore((s) => s.picks);
  const slots = useStore((s) => s.slots);
  const cur = useStore(currentTopicId);
  const moreOpen = useStore((s) => s.moreOpen);
  const mobile = useMobile();
  const now = useNow(30000);
  const [closedOpen, setClosedOpen] = useState(false);

  const all = items.filter((t) => t.topic_id !== cur && forPerson(t));
  const live = all.filter((t) => !t.closed);
  const tn = walkQueue(items, cur).length;

  const groups: [PlainKey, boolean][] = [
    ["Blocked on you", true],
    ["Later", false],
  ];

  return (
    <aside className="rail" id="rail" aria-label={tr("Other topics")}>
      <button className="edge" id="edge" aria-label={tr("Open waiting items of other topics")} onClick={() => setRail(true)}>
        <span className="en">{live.length}</span>
      </button>
      <div className="rin">
        <div className="grab" />
        <div className="rh">
          <h2>{tr("Other topics")}</h2>
          <IconBtn id="railClose" aria-label={tr("Fold")} onClick={() => setRail(false)}>
            <IconRight />
          </IconBtn>
        </div>
        <div className="rb" id="rb">
          {closedOpen && <ClosedList onBack={() => setClosedOpen(false)} />}
          {!closedOpen && groups.map(([label, blocking]) => {
            const list = all.filter((t) => !!(t.closed ? t.closed.blocking : t.blocking) === blocking);
            if (!list.length) return null;
            const ids = [...new Set(list.map((t) => t.topic_id))];
            const oldest = (tp: number) => Math.min(...list.filter((t) => t.topic_id === tp).map((t) => t.created));
            ids.sort((a, b) => oldest(a) - oldest(b));
            return (
              <div key={label}>
                <div className="rg">
                  {blocking && <i className="dot" />}
                  {tr(label)}
                </div>
                {ids.map((tp) => {
                  const topic = topics.find((t) => t.id === tp);
                  const rows = list.filter((t) => t.topic_id === tp);
                  const sorted: Item[] = blocking ? rows.slice().sort((a, b) => a.created - b.created) : sortLater(rows);
                  const key = `${tp}${blocking ? "b" : "l"}`;
                  const shown = moreOpen[key] || !blocking ? sorted : sorted.slice(0, 3);
                  const np = blocking ? planSendBlocking(items, picks, tp).length : 0;
                  const slot = slots.indexOf(tp);
                  const th = findThread(topics, sorted[0].thread_id);
                  return (
                    <div key={key}>
                      <div className="thd">
                        <button className="th" data-topic={topic?.name} onClick={() => { openTopic(tp); if (mobile) setRail(false); }}>
                          {slot > -1 ? `${slot + 1} ` : ""}
                          {topic?.name}
                          {th && th.thread.title.trim().toLowerCase() !== (topic?.name ?? "").trim().toLowerCase() ? ` \u00b7 ${th.thread.title}` : ""}
                          <span className="swc">{rows.length}</span>
                        </button>
                        {np > 0 && (
                          <Btn small data-act="sendtopic" onClick={() => void sendTopic(tp)}>
                            {tr("Send {n}", { n: np })}
                          </Btn>
                        )}
                      </div>
                      {!blocking && planSendQueued(items, picks, tp).length > 0 && (
                        <div className="obx">
                          <OutboxLine topic={tp} />
                        </div>
                      )}
                      <ul className="rl">
                        {shown.map((t) => (
                          <ItemRow key={t.id} item={t} now={now} />
                        ))}
                        {blocking && sorted.length > 3 && !moreOpen[key] && (
                          <li>
                            <LinkBtn onClick={() => set((s) => ({ moreOpen: { ...s.moreOpen, [key]: true } }))}>{tr("+{n} more", { n: sorted.length - 3 })}</LinkBtn>
                          </li>
                        )}
                      </ul>
                    </div>
                  );
                })}
              </div>
            );
          })}
          {!closedOpen && tn > 0 && (
            <Btn small className="goall" data-act="walk" onClick={() => { openWalk(); if (mobile) setRail(false); }}>
              {tr("Go through them ({n})", { n: tn })}
            </Btn>
          )}
          {!closedOpen && <ClosedLink id="railClosed" onClick={() => setClosedOpen(true)} />}
        </div>
      </div>
    </aside>
  );
}
