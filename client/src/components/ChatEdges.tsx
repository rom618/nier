import { toggleWideChat } from "../store/actions";
import { useStore } from "../store/store";
import { t } from "../lang";

export function ChatEdges() {
  const wide = useStore((s) => s.prefs.wideChat);
  const title = wide ? t("Narrow the conversation") : t("Widen the conversation");
  return (
    <>
      {(["left", "right"] as const).map((side) => (
        <button key={side} type="button" className={`chatedge ${side}`} data-side={side} aria-label={title} title={title} aria-pressed={wide} onClick={() => toggleWideChat()}>
          <span aria-hidden="true">{String.fromCharCode((side === "left") === wide ? 0x203a : 0x2039)}</span>
        </button>
      ))}
    </>
  );
}
