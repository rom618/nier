import { useEffect, useRef, useState } from "react";
import type { ToldRule } from "../api/types";
import { togglePick } from "../logic/rules";
import { Btn, Chev } from "./Primitives";

interface Props {
  rules: ToldRule[];
  initial: string[];
  onBack: () => void;
  onUse: (chosen: string[]) => void;
}

function Choice({ rule, on, onPick }: { rule: ToldRule; on: boolean; onPick: () => void }) {
  return (
    <button type="button" className={`opt hasd${on ? " on" : ""}`} data-rule={rule.id} role="checkbox" aria-checked={on} aria-disabled={rule.unavailable ? true : undefined} title={rule.unavailable?.why} onClick={onPick}>
      <span className="optt">
        <span className="optl">
          {rule.title}
          {rule.unavailable && <span className="tag">{rule.unavailable.tag}</span>}
        </span>
        <span className="optd">{rule.why}</span>
      </span>
      <span className="cb" />
    </button>
  );
}

/** The proposed coding rules: nothing is kept before "Use these rules". */
export function CodingRules({ rules, initial, onBack, onUse }: Props) {
  const [picks, setPicks] = useState(initial);
  const [at, setAt] = useState(rules[0]?.id);
  const [reading, setReading] = useState(true);
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  return (
    <dialog
      className="optwin"
      id="coding"
      ref={dialog}
      aria-labelledby="codingTitle"
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onBack();
      }}
    >
      <div className="page">
        <div className="pin">
          <div className="phead">
            <h2 id="codingTitle">Coding rules</h2>
          </div>
          <p className="rsum">Tick the ones you want. Nothing applies before you confirm.</p>
          <div className="optrows">
            {rules.map((r) => (
              <div className="optbox" key={r.id}>
                <Choice
                  rule={r}
                  on={picks.includes(r.id)}
                  onPick={() => {
                    setAt(r.id);
                    if (!r.unavailable) setPicks((p) => togglePick(rules, p, r.id));
                  }}
                />
                {at === r.id && (
                  <div className="optread">
                    <button type="button" className="optsum" aria-expanded={reading} onClick={() => setReading(!reading)}>
                      What the agent reads
                      <Chev open={reading} />
                    </button>
                    {reading && <p className="txt">{r.text}</p>}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      </div>
      <div className="optfoot">
        <div className="pin optrow">
          <p className="csum" aria-live="polite">
            {picks.length} of {rules.length} chosen
          </p>
          <div className="optend">
            <Btn id="codingBack" onClick={onBack}>
              Back
            </Btn>
            <Btn variant="primary" id="codingUse" onClick={() => onUse(picks)}>
              Use these rules
            </Btn>
          </div>
        </div>
      </div>
    </dialog>
  );
}
