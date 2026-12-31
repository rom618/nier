import { useEffect } from "react";
import { setModal, setRail } from "../store/actions";
import { useCurrent, useFirstTopic } from "../store/selectors";
import { useStore } from "../store/store";
import { isChatTopic } from "../logic/topics";
import { AgentColumn, AgentView, useAgentsOpen } from "./AgentColumn";
import { ChatEdges } from "./ChatEdges";
import { ChatHead } from "./ChatHead";
import { Composer } from "./composer/Composer";
import { FindBar } from "./FindBar";
import { MarginLater } from "./LaterList";
import { Messages } from "./Messages";
import { Btn } from "./Primitives";
import { Rail } from "./Rail";
import { SentStrip } from "./SentStrip";
import { WalkBar } from "./WalkBar";
import { t } from "../lang";

export function ChatScreen() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const activity = useStore((s) => (s.current === null ? null : (s.activity[s.current] ?? null)));
  const rail = useStore((s) => s.rail);
  const agSel = useStore((s) => s.agSel);
  const loaded = useStore((s) => s.loaded);
  const loadError = useStore((s) => s.loadError);
  const othersCount = useStore((s) => s.items.filter((t) => t.topic_id !== cur?.topic.id).length);
  const agOpen = useAgentsOpen();
  const first = useFirstTopic();

  useEffect(() => {
    if (!othersCount && rail) setRail(false);
  }, [othersCount, rail]);

  return (
    <section className="view" id="v-chat" data-rail={rail ? "open" : "closed"} data-ag={agOpen ? "open" : "closed"}>
      <AgentColumn />
      <section className={`convo${agSel ? " viewing" : ""}`} aria-label={t("Conversation")}>
        <ChatHead />
        <WalkBar />
        {cur && isChatTopic(cur.topic) && !agSel && <SentStrip />}
        {agSel && <AgentView />}
        {cur && events ? (
          <Messages thread={cur.thread.id} events={events} activity={activity} />
        ) : first ? (
          <div className="thread nothing" id="thread">
            <div className="firsttopic">
              <div className="sysline">{t("A topic is one piece of work, with its own conversation and files.")}</div>
              <Btn variant="primary" id="firstTopic" onClick={() => setModal("newTopic")}>
                {t("Create your first topic")}
              </Btn>
            </div>
          </div>
        ) : (
          <div className="thread" id="thread">
            <div className="inner">
              <div className="sysline">{loadError ? t("Cannot reach the backend: {error}", { error: loadError }) : loaded ? t("No topic selected") : t("Loading")}</div>
            </div>
          </div>
        )}
        <FindBar />
        <Composer />
        <ChatEdges />
      </section>
      <Rail />
      <MarginLater />
      <div className="scrim" id="scrim" onClick={() => setRail(false)} />
    </section>
  );
}
