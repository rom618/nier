import { useRef } from "react";
import { ageStr, barAge, minutesSince } from "../logic/format";
import { isMac, keyLabel } from "../logic/os";
import { markLabel, markOf, topicState, topicSubtitle, waitingSince } from "../logic/threads";
import { waitingToSend } from "../logic/outbox";
import { closeSlot, openSlot, setModal, setRail, swapSlots, toggleChat } from "../store/actions";
import { CHAT_NOT_READY, chatMissing, isChatTopic } from "../logic/topics";
import { useStore } from "../store/store";
import { IconChat, IconSearch } from "./Icon";
import { Ind, useNow } from "./Primitives";
import { useSlotColumns } from "./slotWidths";
import { t as tr } from "../lang";

export function SlotBar() {
  const slots = useStore((s) => s.slots);
  const topics = useStore((s) => s.topics);
  const items = useStore((s) => s.items);
  const current = useStore((s) => s.current);
  const view = useStore((s) => s.view);
  const picks = useStore((s) => s.picks);
  const readOnly = useStore((s) => s.readOnly);
  const loaded = useStore((s) => s.loaded);
  const events = useStore((s) => s.events);
  const lastThread = useStore((s) => s.lastThread);
  const now = useNow(30000);
  const drag = useRef<number | null>(null);
  const columns = useSlotColumns(slots.map((tid) => topics.find((t) => t.id === tid)?.name ?? null));
  const curTopic = topics.find((t) => t.threads.some((x) => x.id === current))?.id ?? null;

  const onChat = view === "chat" && topics.some((t) => isChatTopic(t) && t.threads.some((x) => x.id === current));
  const noChat = chatMissing(topics, loaded);
  const oneRow = slots.slice(10).every((x) => x === null);
  const chat = topics.find(isChatTopic);
  const chatState = chat ? markOf(topicState(chat, items)) : "none";
  const chatDot = chatState === "needs" || chatState === "turn";
  const chatLabel = noChat ? tr(CHAT_NOT_READY) : keyLabel(chatDot ? tr("Chat (Alt C): {state}", { state: markLabel(chatState, 0) }) : tr("Chat (Alt C)"), isMac());
  const nb = items.filter((t) => !t.closed && t.blocking && t.topic_id !== curTopic && !picks[t.id] && !waitingToSend(t)).length;

  return (
    <div className="slotwrap" id="slotwrap">
      <button
        className="icon sbtn chatbtn"
        id="chatBtn"
        aria-label={chatLabel}
        title={chatLabel}
        aria-pressed={onChat}
        disabled={noChat}
        onClick={() => void toggleChat()}
      >
        <IconChat />
        {chatDot && <i className={chatState === "turn" ? "dot new" : "dot"} />}
      </button>
      <nav className={`slotbar${oneRow ? " one" : ""}`} id="slotbar" aria-label={tr("Topic slots")} style={columns}>
        {slots.map((tid, i) => {
          const t = tid === null ? null : topics.find((x) => x.id === tid);
          if (!t) {
            return (
              <button
                key={i}
                className="slot empty"
                data-i={i}
                tabIndex={-1}
                aria-label={tr("Slot {n}, empty: choose a topic", { n: i + 1 })}
                title={tr("Choose a topic for this slot")}
                onClick={() => openSlot(i)}
                onDragOver={(e) => {
                  if (drag.current !== null) e.preventDefault();
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (!readOnly && drag.current !== null && drag.current !== i) swapSlots(drag.current, i);
                  drag.current = null;
                }}
              >
                <span className="sn">{i + 1}</span>
              </button>
            );
          }
          const ts = topicState(t, items);
          const mark = markOf(ts);
          const on = view === "chat" && t.id === curTopic;
          const since = waitingSince(t, items, events);
          const minutes = since === null ? null : minutesSince(since, now);
          const age = minutes === null ? null : ageStr(minutes);
          const what = markLabel(mark, ts.background);
          const label = mark === "none" && ts.background > 0 ? tr("{state} ({n} running)", { state: what, n: ts.background }) : what;
          const state = age ? tr("{state} for {time}", { state: label, time: age }) : label;
          const named = tr("{name}: {state}", { name: t.name, state });
          const sub = topicSubtitle(t, lastThread[t.id]);
          return (
            <button
              key={i}
              className={`slot${on ? " active" : ""}${mark === "turn" || mark === "needs" ? " unread" : ""}`}
              title={sub ? `${named}\n${sub}` : named}
              data-i={i}
              data-topic={t.name}
              draggable={!readOnly}
              aria-label={tr("Slot {n}, {name}, {state}", { n: i + 1, name: t.name, state })}
              onClick={() => openSlot(i)}
              onAuxClick={(e) => {
                if (e.button !== 1 || readOnly) return;
                e.preventDefault();
                void closeSlot(i);
              }}
              onDragStart={(e) => {
                drag.current = i;
                try {
                  e.dataTransfer.setData("text/plain", String(i));
                } catch {
                  drag.current = i;
                }
              }}
              onDragOver={(e) => {
                if (drag.current !== null) e.preventDefault();
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (!readOnly && drag.current !== null && drag.current !== i) swapSlots(drag.current, i);
                drag.current = null;
              }}
            >
              <span className="sn">{i + 1}</span>
              <span className="st">
                <span className="slr">
                  <span className="sl">{t.name}</span>
                  {minutes !== null && <span className="sa">{barAge(minutes)}</span>}
                </span>
                {sub && <span className="sl2">{sub}</span>}
              </span>
              <Ind mark={mark} bg={ts.background} />
              <span
                className="sx"
                role="button"
                aria-label={tr("Close slot {n}, {name}", { n: i + 1, name: t.name })}
                title={keyLabel(tr("Close this slot (middle-click works too). The topic stays; it comes back when it needs you, or with Ctrl K"), isMac())}
                onClick={(e) => {
                  e.stopPropagation();
                  void closeSlot(i);
                }}
              >
                {"\u00d7"}
              </span>
            </button>
          );
        })}
      </nav>
      <div className="slotx" id="slotx">
        <button className="icon sbtn phoneonly" id="swBtn" aria-label={keyLabel(tr("Switch topic (Ctrl K)"), isMac())} title={keyLabel(tr("Ctrl K"), isMac())} onClick={() => setModal("switcher")}>
          <IconSearch />
        </button>
        {nb > 0 && (
          <button className="slot more phoneonly" id="needChip" onClick={() => setRail(true)}>
            <i className="dot" />
            {nb}
          </button>
        )}
      </div>
    </div>
  );
}
