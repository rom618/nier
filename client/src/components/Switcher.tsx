import { useEffect, useMemo, useRef, useState } from "react";
import * as api from "../api/client";
import type { AllHit, Topic } from "../api/types";
import { engineTags, initialEngine, pickable } from "../logic/engines";
import { dateTimeText } from "../logic/format";
import { dayLabel } from "../logic/events";
import { hitPlace, wantsConversationSearch } from "../logic/searchAll";
import { fuzzy } from "../logic/keys";
import { firstFree, slotOf } from "../logic/slots";
import { type Group, byWaiting, groupOf, markOf, topicState } from "../logic/threads";
import { listedTopics, newTopicSlot, openCount, sortTopics, topicLabel } from "../logic/topics";
import { cancelPick, chooseMoveTarget, createTopicNamed, moveTopic, openHit, openTopic, pinTopic, placeTopic, setModal, showSort, closeSlot, takeRetryName } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, Chip, Ind, Modal } from "./Primitives";
import { EnginePick } from "./EnginePick";
import { type PlainKey, t as tr, tn } from "../lang";

const LABELS: Record<Group, PlainKey> = {
  needs: "Needs you",
  turn: "Your turn",
  working: "Working##mark",
  recent: "Recent",
  paused: "Paused",
  done: "Done##group",
  archive: "Archived",
};

function score(q: string, topic: Topic): number | null {
  const a = fuzzy(q, topic.name);
  const b = fuzzy(q, `${topic.name} ${topic.threads.map((x) => x.title).join(" ")}`);
  if (a === null && b === null) return null;
  return a === null ? b! + 20 : a;
}

interface RowProps {
  t: Topic;
  i: number;
  sel: number;
  topics: Topic[];
  free: number;
  open: (t: Topic) => void;
}

function TopicRow({ t, i, sel, topics, free, open }: RowProps) {
  const items = useStore((s) => s.items);
  const engines = useStore((s) => s.engines);
  const slots = useStore((s) => s.slots);
  const readOnly = useStore((s) => s.readOnly);
  const pick = useStore((s) => s.pickTarget);
  const pos = slotOf(slots, t.id);
  const into = t.moved_to ? topics.find((x) => x.id === t.moved_to?.topic_id)?.name : undefined;
  const last = t.threads.length ? t.threads[0].last_line : into ? tr("now in {topic}", { topic: into }) : "";
  const count = openCount(t, items);
  const ts = topicState(t, items);
  const label = topicLabel(t);
  return (
        <div className={`swr${i === sel ? " sel" : ""}${t.pending ? " pending" : ""}`} data-i={i} title={t.pending ? tr("Creating") : undefined}>
          <button className="swopen" data-open={t.name} onClick={() => open(t)}>
            <Ind mark={markOf(ts)} bg={ts.background} />
            <span>{t.name}</span>
            {label && <span className="tag">{label}</span>}
            {engineTags(t, engines).map((e) => (
              <span key={e.name} className="tag eng" data-engine={e.name} title={e.label}>
                {e.label}
              </span>
            ))}
            {count > 0 && (
              <span className={`swc${ts.needs ? " amb" : ""}`} title={tn(count, "{n} open item", "{n} open items")} aria-label={tn(count, "{n} open item", "{n} open items")}>
                {count}
              </span>
            )}
            {pos > -1 && (
              <span className="swk" title={tr("In slot {n}", { n: pos + 1 })} aria-label={tr("in slot {n}", { n: pos + 1 })}>
                {pos + 1}
              </span>
            )}
            {last && <span className="swn swlast">{last}</span>}
          </button>
          {pick || readOnly || t.pending ? null : pos > -1 ? (
            <>
              {free > -1 && (
                <button className="swpin" onClick={() => moveTopic(t.id)}>
                  {tr("Move to {n}", { n: free + 1 })}
                </button>
              )}
              <button className="swpin" onClick={() => closeSlot(pos)}>
                {tr("Unpin")}
              </button>
            </>
          ) : (
            free > -1 && (
              <button className="swpin" onClick={() => pinTopic(t.id)}>
                {tr("Pin to {n}", { n: free + 1 })}
              </button>
            )
          )}
        </div>
  );
}

export function Switcher({ naming: startNaming = false }: { naming?: boolean }) {
  const allTopics = useStore((s) => s.topics);
  const topics = useMemo(() => listedTopics(allTopics), [allTopics]);
  const items = useStore((s) => s.items);
  const engines = useStore((s) => s.engines);
  const events = useStore((s) => s.events);
  const slots = useStore((s) => s.slots);
  const readOnly = useStore((s) => s.readOnly);
  const assign = useStore((s) => s.assignSlot);
  const pick = useStore((s) => s.pickTarget);
  const pickSource = useStore((s) => {
    const pt = s.pickTarget;
    return pt && "thread" in pt ? s.topics.find((t) => t.threads.some((x) => x.id === pt.thread)) : undefined;
  });
  const needsOnly = useStore((s) => s.switcherNeeds);
  const [q, setQ] = useState(() => takeRetryName("topic"));
  const [sel, setSel] = useState(0);
  const [onlyNeeds, setOnlyNeeds] = useState(false);
  const [naming, setNaming] = useState(startNaming);
  const [step, setStep] = useState<{ name: string; engine: string } | null>(null);
  const [hits, setHits] = useState<{ q: string; list: AllHit[] }>({ q: "", list: [] });
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);

  const query = q.trim().toLowerCase();
  const searchAll = !pick && wantsConversationSearch(query, topics) ? q.trim() : "";
  useEffect(() => {
    if (!searchAll) return;
    let alive = true;
    const t = setTimeout(() => {
      api
        .searchAll(searchAll)
        .then((list) => alive && setHits({ q: searchAll, list }))
        .catch(() => alive && setHits({ q: searchAll, list: [] }));
    }, 200);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [searchAll]);
  const found = searchAll && hits.q === searchAll ? hits.list : [];
  const free = firstFree(slots);
  const { groups, rows } = useMemo(() => {
    const order: Group[] = (needsOnly || onlyNeeds) && !query ? ["needs"] : ["needs", "turn", "working", "recent", "paused", "done", "archive"];
    const rows: Topic[] = [];
    const groups = order.flatMap((g) => {
      const list = topics.filter((t) => {
        if (groupOf(t, items) !== g) return false;
        if (pick && t.id === pickSource?.id) return false;
        if (g === "archive" && !query) return false;
        if (needsOnly && !onlyNeeds && !query && slots.includes(t.id)) return false;
        return !query || score(query, t) !== null;
      });
      if (query) list.sort((a, b) => score(query, a)! - score(query, b)!);
      else list.splice(0, list.length, ...(g === "turn" ? byWaiting(list, items, events) : sortTopics(list, items)));
      if (!list.length) return [];
      rows.push(...list);
      return [{ g, list }];
    });
    return { groups, rows };
  }, [topics, items, events, slots, needsOnly, onlyNeeds, query, pick, pickSource]);

  const close = () => (pick ? cancelPick() : setModal(null));
  const open = (t: Topic) => {
    if (pick) {
      void chooseMoveTarget(t);
      return;
    }
    const target = assign;
    close();
    if (target !== null && !t.pending) void placeTopic(t.id, target);
    openTopic(t.id);
  };
  const jump = (h: AllHit) => {
    close();
    void openHit(h);
  };
  const canNew = !pick && !readOnly;
  const slot = newTopicSlot(allTopics, q);
  const newAt = !canNew ? -1 : slot === "first" ? 0 : rows.length;
  const off = newAt === 0 ? 1 : 0;
  const hitAt = rows.length + (canNew ? 1 : 0);
  const total = hitAt + found.length;
  const name = q.trim();
  const create = () => {
    if (!name) {
      setNaming(true);
      input.current?.focus();
      return;
    }
    setStep({ name, engine: initialEngine(pickable(engines), "claude-code") });
  };
  const submit = () => {
    if (!step) return;
    createTopicNamed(step.name, step.engine, assign);
  };
  const newEntry = canNew && (
    <div key="new" className={`swr${newAt === sel ? " sel" : ""}`} data-i={newAt}>
      <button className="swopen" id="swNew" onClick={create}>
        <span>{name ? tr("New topic \u201c{name}\u201d", { name }) : tr("New topic\u2026")}</span>
      </button>
    </div>
  );
  let idx = off - 1;

  return (
    <Modal id="sw" onClose={close}>
      <div className="mbox">
        {step && (
          <div className="newstep" id="newTopicStep">
            <div className="swg">{tr("New topic \u201c{name}\u201d: which engine?", { name: step.name })}</div>
            <EnginePick value={step.engine} onChange={(engine) => setStep({ ...step, engine })} onSubmit={submit} autoFocus />
            <div className="hint">{pickable(engines).length > 1 && `${tr("Arrows or 1 to {n} to choose,", { n: pickable(engines).length })} `}{tr("Enter creates, Esc cancels. You can change it per thread later.")}</div>
            <div className="acts">
              <Btn variant="primary" id="newTopicCreate" onClick={submit}>
                {tr("Create")}
              </Btn>
              <Btn id="newTopicBack" onClick={() => setStep(null)}>
                {tr("Back")}
              </Btn>
            </div>
          </div>
        )}
        {!step && pick && (
          <div className="swg" id="swPick">
            {"route" in pick ? tr("Send this message to which topic?") : tr("Move this thread to which topic?")}
          </div>
        )}
        {!step && assign !== null && (
          <div className="swg" id="swAssign">
            {tr("Slot {n} is empty: choose the topic that goes here", { n: assign + 1 })}
          </div>
        )}
        {!step && <input
          ref={input}
          id="swq"
          type="search"
          placeholder={naming ? tr("Name the new topic") : tr("Search topics")}
          aria-label={tr("Search topics")}
          autoComplete="off"
          value={q}
          onChange={(e) => {
            setQ(e.target.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              const n = total;
              if (n) setSel((sel + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
            }
            if (e.key === "Enter") {
              if (canNew && sel === newAt) create();
              else if (sel >= hitAt && found[sel - hitAt]) jump(found[sel - hitAt]);
              else if (rows[sel - off]) open(rows[sel - off]);
            }
          }}
        />}
        {!step && <div className="swfilter">
          <Chip id="swNeeds" pressed={onlyNeeds} onClick={() => { setOnlyNeeds(!onlyNeeds); setSel(0); }}>
            {tr("Needs you")}
          </Chip>
        </div>}
        {!step && <div className="swres" id="swres">
          {newAt === 0 && newEntry}
          {groups.map(({ g, list }) => (
            <div key={g}>
              {!((needsOnly || onlyNeeds) && !query) && <div className="swg">{tr(LABELS[g])}</div>}
              {list.map((t) => {
                idx++;
                return <TopicRow key={t.id} t={t} i={idx} sel={sel} topics={topics} free={free} open={open} />;
              })}
            </div>
          ))}
          {!rows.length && !canNew && <div className="swg">{tr("No match")}</div>}
          {newAt > 0 && newEntry}
          {searchAll && hits.q === searchAll && (
            <div id="swAll">
              <div className="swg">{found.length ? tr("Search in all conversations") : tr("No match in any conversation")}</div>
              {found.map((h, k) => (
                <div key={`${h.kind}${h.event_id ?? h.transcript_id ?? h.topic_id}`} className={`swr swhit${hitAt + k === sel ? " sel" : ""}`} data-i={hitAt + k}>
                  <button className="swopen" data-hit={h.event_id ?? ""} onClick={() => jump(h)}>
                    <span className="swwhere">
                      <span>{hitPlace(h)}</span>
                      {h.kind === "session" && <span className="tag">{tr("session##tag")}</span>}
                      {h.archived && <span className="tag">{tr("archived")}</span>}
                      <span className="swn" title={dateTimeText(h.ts)}>{dayLabel(h.ts, Date.now())}</span>
                    </span>
                    <span className="swsnip">{h.snippet}</span>
                  </button>
                </div>
              ))}
            </div>
          )}
          {!pick && !readOnly && (
            <button className="swopen swsort" id="swSort" onClick={showSort}>
              {tr("Sort topics")}
            </button>
          )}
        </div>}
      </div>
    </Modal>
  );
}
