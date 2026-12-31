import { type Pastes, hidePaste, pasteStates, showPaste } from "../../logic/paste";
import { t } from "../../lang";

export function PastedChips({ value, pastes, onChange }: { value: string; pastes: Pastes; onChange: (v: string) => void }) {
  const list = pasteStates(value, pastes);
  if (!list.length) return null;
  return (
    <div className="pastes" id="pastes">
      {list.map((p) => (
        <button
          key={p.label}
          type="button"
          className={`pastec${p.shown ? " on" : ""}`}
          title={p.shown ? t("Fold it back into its label") : t("Show the text in the box")}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onChange(p.shown ? hidePaste(value, p.label, pastes) : showPaste(value, p.label, pastes))}
        >
          {p.label.replace(/^\[|\]$/g, "")} {"·"} {p.shown ? t("Hide") : t("Show")}
        </button>
      ))}
    </div>
  );
}
