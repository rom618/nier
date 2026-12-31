import { useEffect } from "react";
import { findThread } from "../logic/threads";
import { waitingIn, walkNext } from "../logic/walk";
import { endWalk, walkBack, walkStep } from "../store/actions";
import { useStore } from "../store/store";
import { Btn } from "./Primitives";
import { t } from "../lang";

export function WalkBar() {
  const walk = useStore((s) => s.walk);
  const items = useStore((s) => s.items);
  const topics = useStore((s) => s.topics);
  const current = useStore((s) => s.current);
  const left = !!walk && current !== walk.queue[walk.i].thread;

  useEffect(() => {
    if (left) endWalk();
  }, [left]);

  if (!walk || left) return null;
  const waits = !!waitingIn(items, walk.queue[walk.i]);
  const prev = walkNext(walk, items, -1);
  const next = walkNext(walk, items, 1);
  const nextName = next === null ? null : topics.find((x) => x.id === walk.queue[next].topic)?.name;
  const from = walk.from === null ? null : findThread(topics, walk.from)?.topic.name;

  return (
    <div className="walk" id="walk" role="group" aria-label={t("Waiting on you")}>
      <span className="walkc" role="status">
        {waits ? t("Waiting on you: {n} of {total}", { n: walk.i + 1, total: walk.queue.length }) : t("Answered")}
      </span>
      {prev !== null && (
        <Btn small data-act="walkprev" onClick={() => walkStep(-1)}>
          {t("Previous")}
        </Btn>
      )}
      {next !== null && (
        <Btn small variant={waits ? "plain" : "primary"} data-act="walknext" onClick={() => walkStep(1)}>
          {t("Next: {name}", { name: nextName ?? "" })}
        </Btn>
      )}
      <Btn small variant={!waits && next === null ? "primary" : "ghost"} data-act="walkback" onClick={walkBack}>
        {from ? t("Back to {name}", { name: from }) : t("Done##button")}
      </Btn>
    </div>
  );
}
