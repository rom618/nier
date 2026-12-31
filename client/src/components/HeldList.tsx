import type { Held } from "../api/types";
import { isMac, keyLabel } from "../logic/os";
import { useStore } from "../store/store";
import { t } from "../lang";

const NONE: Held[] = [];

export function HeldList({ thread }: { thread: number }) {
  const held = useStore((s) => s.held[thread] ?? NONE);
  const hold = useStore((s) => !!s.hold[thread]);
  if (!held.length) return null;
  return (
    <div className="held" id="held">
      {held.map((h, i) => (
        <div className="msg user held-msg" key={h.id} data-held={h.id}>
          <div className="bubble held-bubble">{h.text}</div>
          <div className="stamp">
            {t("queued, sent when the agent finishes")}
            {hold && i === held.length - 1 && t(", Up to edit")}
            {keyLabel(t(", Ctrl Enter to send now"), isMac())}
          </div>
        </div>
      ))}
    </div>
  );
}
