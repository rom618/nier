import { chooseModelEffort, runNierCommand, setModal, toggleMeta } from "../store/actions";
import { useCaps, useCurrent } from "../store/selectors";
import { metaShown } from "../logic/engines";
import { useStore } from "../store/store";
import { percent, tok } from "../logic/format";
import { cacheLine, chipView, contextLine, contextPct, modelLabel, modelMatches, pctLevel } from "../logic/meta";
import { isMac, keyLabel } from "../logic/os";
import { Btn, Chip, Modal, useNow } from "./Primitives";
import { t } from "../lang";

export function MetaChip() {
  const cur = useCurrent();
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const caps = useCaps();
  const view = chipView(meta, cur?.thread.model_effective ?? cur?.thread.model, cur?.thread.effort_effective ?? cur?.thread.effort);
  if (!cur || !view || !metaShown(caps)) return null;
  const level = view.pct === null ? "ok" : pctLevel(view.pct);
  return (
    <button id="metaChip" className={`metachip ${level}`} title={keyLabel(t("Model, effort, context (Alt P)"), isMac())} aria-label={view.pct !== null ? t("{model}, {effort} effort, context {n}%", { model: view.model, effort: view.effort, n: view.pct }) : t("{model}, {effort} effort", { model: view.model, effort: view.effort })} onClick={toggleMeta}>
      <span className="mm">{view.model}</span>
      {view.effort && <span className="me">{view.effort}</span>}
      {view.pct !== null && (
        <span className="mctx" aria-hidden="true">
          <span className={`ub${level === "high" ? " warn" : ""}`}>
            <i style={{ width: `${Math.min(100, view.pct)}%` }} />
          </span>
          <span className="mp">{percent(view.pct)}</span>
        </span>
      )}
    </button>
  );
}

export function MetaMenu() {
  const cur = useCurrent();
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const note = useStore((s) => (s.current === null ? "" : (s.metaApplies[s.current] ?? "")));
  const now = useNow(1000);
  const caps = useCaps();
  const engines = useStore((s) => s.engines);
  if (!cur) return null;
  const thread = cur.thread;
  const engine = engines[thread.engine];
  const models = engine?.models ?? [];
  const main = models.filter((m) => m.group === "main");
  const older = models.filter((m) => m.group !== "main");
  const label = (id: string) => models.find((m) => m.id === id)?.label ?? modelLabel(id);
  const effort = thread.effort ?? thread.effort_effective ?? meta?.effort ?? "";
  const pct = contextPct(meta);
  return (
    <Modal id="meta" className="sheet" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="metam">
          {caps.has("models") && (
          <>
          <h3>{t("Model ({engine})", { engine: engine?.label ?? thread.engine })}</h3>
          {engine?.models_error && (
            <div className="mnote" title={engine.models_error}>
              {t("Model list unavailable")}
            </div>
          )}
          <div className="mrad" role="radiogroup" aria-label={t("Model")}>
            {[null, ...main].map((m) => (
              <Chip key={m?.id ?? "default"} role="radio" aria-checked={modelMatches(thread.model, m?.id ?? null)} pressed={modelMatches(thread.model, m?.id ?? null)} data-model={m?.id ?? "default"} onClick={() => void chooseModelEffort({ model: m?.id ?? null })}>
                {m === null ? (engine?.default_model ? t("Default ({model})", { model: label(engine.default_model) }) : t("Default")) : m.label}
              </Chip>
            ))}
          </div>
          {(older.length > 0 || (thread.model && !models.some((m) => m.id === thread.model))) && (
            <>
              <h3>{t("Older models")}</h3>
              <div className="mrad" role="radiogroup" aria-label={t("Older models")}>
                {older.map((m) => (
                  <Chip key={m.id} role="radio" aria-checked={modelMatches(thread.model, m.id)} pressed={modelMatches(thread.model, m.id)} data-model={m.id} onClick={() => void chooseModelEffort({ model: m.id })}>
                    {m.label}
                  </Chip>
                ))}
                {thread.model && !models.some((m) => m.id === thread.model) && (
                  <Chip role="radio" aria-checked pressed data-model={thread.model}>
                    {modelLabel(thread.model)}
                  </Chip>
                )}
              </div>
            </>
          )}
          </>
          )}
          {caps.has("effort") && (
          <>
          <h3>{t("Effort")}</h3>
          <div className="seg" role="radiogroup" aria-label={t("Effort")}>
            {(engine?.efforts ?? []).map((x) => (
              <button key={x} type="button" role="radio" aria-checked={effort === x} aria-pressed={effort === x} data-effort={x} onClick={() => void chooseModelEffort({ effort: x })}>
                {x}
              </button>
            ))}
          </div>
          </>
          )}
          {note && <div className="mnote" id="metaNote">{note}</div>}
          {meta && caps.has("statusline") && (
            <>
              <h3>{t("Context")}</h3>
              <div className={`cbar ${pctLevel(pct ?? 0)}`} role="progressbar" aria-valuenow={pct ?? undefined} aria-valuemin={0} aria-valuemax={100}>
                <i style={{ width: `${Math.min(100, pct ?? 0)}%` }} />
              </div>
              <div className="mrow">
                <span id="metaCtx" title={t("Model window: {n} tokens", { n: tok(meta.ctx_size) })}>
                  {contextLine(meta)}
                </span>
                {caps.has("warming") && <span id="metaCache">{cacheLine(meta, now)}</span>}
              </div>
              <div className="mact">
                {caps.has("compact") && (
                  <Btn small onClick={() => { runNierCommand("compact"); setModal(null); }}>
                    {t("Compact")}
                  </Btn>
                )}
                <Btn small onClick={() => { runNierCommand("clear"); setModal(null); }}>
                  {t("Clear##context")}
                </Btn>
              </div>
            </>
          )}
        </div>
      </div>
    </Modal>
  );
}
