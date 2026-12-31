import { useEffect } from "react";
import type { Thread, Topic } from "../api/types";
import { buttonState } from "../logic/listeners";
import { setModal } from "../store/actions";
import { loadListeners } from "../store/listeners";
import { useStore } from "../store/store";
import { t } from "../lang";
import { IconListen } from "./Icon";
import { ListenersWindow } from "./ListenersWindow";
import { Chip, useMobile } from "./Primitives";

export function ListenersChip({ topic, thread }: { topic: Topic; thread: Thread }) {
  const list = useStore((s) => s.listeners[topic.id]);
  const open = useStore((s) => s.modal === "listeners");
  const readOnly = useStore((s) => s.readOnly);
  const mobile = useMobile();
  const threads = topic.threads.map((t) => t.id).join();
  useEffect(() => {
    if (!topic.pending) void loadListeners(topic.id);
  }, [topic.id, topic.pending, threads]);
  const { count, word, tone } = buttonState(list ?? []);
  return (
    <>
      {/* A read-only view has no "…" menu, so the phone keeps the button there. */}
      <Chip id="listenersChip" title={t("Listeners of this topic")} hidden={topic.pending || (mobile && !readOnly)} onClick={() => setModal("listeners")}>
        <IconListen />
        <span className="cl">{t("listeners")}</span>
        {count > 0 && (
          <span className={tone === "bad" ? "bad lcount" : tone === "attn" ? "amb" : undefined}>
            {count}
            {word && <span className="cl"> {t(word)}</span>}
          </span>
        )}
      </Chip>
      {open && <ListenersWindow key={topic.id} topic={topic} thread={thread} />}
    </>
  );
}
