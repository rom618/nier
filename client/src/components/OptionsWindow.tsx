import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { type OptionRow, type Ticks, changeLine, formTitle, optionRows, savesOf, sections, setEvery, tickOf } from "../logic/options";
import type { OptionView } from "../api/types";
import { closeOptions, desktopApp, loadOptions, offerOptions, openedByItself, saveOptions } from "../store/options";
import { useStore } from "../store/store";
import { Btn } from "./Primitives";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function Choice({ row, on, onToggle, onHighlight }: { row: OptionRow; on: boolean; onToggle: () => void; onHighlight: () => void }) {
  return (
    <button
      type="button"
      className={`opt${on ? " on" : ""}`}
      data-option={row.id}
      role="checkbox"
      aria-checked={on}
      aria-disabled={row.locked ? true : undefined}
      aria-describedby="optWhy"
      title={row.locked ? `${row.description}. ${row.locked.why}` : row.description}
      onFocus={onHighlight}
      onClick={(e) => {
        e.currentTarget.focus();
        if (!row.locked) onToggle();
      }}
    >
      <span className="optl">{row.name}</span>
      {row.isNew && <span className="tag act optnew">new</span>}
      {row.locked && <span className="tag">{row.locked.tag}</span>}
      <span className="cb" />
    </button>
  );
}

function useOptions() {
  const notify = useStore((s) => s.prefs.notify);
  const [view, setView] = useState<OptionView[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => {
    setError(null);
    loadOptions()
      .then((v) => setView(v.options))
      .catch((e) => setError(`Could not read the options: ${message(e)}`));
  };
  useEffect(load, []);
  return { rows: view && optionRows(view, { desktop: desktopApp(), notify }), error, setError, load };
}

function moveFocus(from: EventTarget, step: number) {
  const list = Array.from((from as HTMLElement).closest("dialog")!.querySelectorAll<HTMLElement>("[data-option]"));
  const at = list.indexOf(from as HTMLElement);
  list[at < 0 ? 0 : (at + step + list.length) % list.length]?.focus();
}

function OptionsForm() {
  const { rows, error, setError, load } = useOptions();
  const [ticks, setTicks] = useState<Ticks>({});
  const [at, setAt] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Opened by itself, a letter may be one meant for the message box: letters act only after a click in the window.
  const [armed, setArmed] = useState(() => !openedByItself());
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  const loaded = rows !== null;
  useEffect(() => dialog.current?.querySelector<HTMLElement>("[data-option]")?.focus(), [loaded]);
  const leave = () => {
    dialog.current?.close();
    closeOptions();
  };
  const confirm = async () => {
    if (!rows || busy) return;
    setBusy(true);
    setError(null);
    try {
      await saveOptions(savesOf(rows, ticks));
      leave();
    } catch (e) {
      setError(`Could not save: ${message(e)}`);
      setBusy(false);
    }
  };
  const every = (value: (row: OptionRow) => boolean) => rows && setTicks(setEvery(rows, value));
  const all = () => every(() => true);
  const none = () => every(() => false);
  const defaults = () => every((r) => r.initial);
  const keys = (e: KeyboardEvent) => {
    e.stopPropagation();
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const letters: Record<string, () => unknown> = armed ? { q: leave, a: all, n: none, d: defaults, i: confirm } : {};
    const run: Record<string, () => unknown> = { ...letters, Escape: leave, ArrowDown: () => moveFocus(e.target, 1), ArrowUp: () => moveFocus(e.target, -1) };
    if (!Object.hasOwn(run, e.key)) return;
    e.preventDefault();
    run[e.key]();
  };
  const current = rows?.find((r) => r.id === at);
  return (
    <dialog className="optwin" id="options" ref={dialog} aria-labelledby="optTitle" onKeyDown={keys} onPointerDown={() => setArmed(true)} onCancel={(e) => e.preventDefault()}>
      <div className="page">
        <div className="pin">
          <div className="phead">
            <h2 id="optTitle">{rows ? formTitle(rows) : "Options"}</h2>
          </div>
          {sections(rows ?? []).map((s) => (
            <div key={s.title} role="group" aria-label={s.title}>
              <h3 className="seth">{s.title}</h3>
              <div className="optrows">
                {s.rows.map((r) => (
                  <Choice key={r.id} row={r} on={tickOf(r, ticks)} onHighlight={() => setAt(r.id)} onToggle={() => setTicks((t) => ({ ...t, [r.id]: !tickOf(r, t) }))} />
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
      <div className="optfoot">
        <div className="pin">
          <p id="optWhy">{current && (current.locked ? `${current.description}. ${current.locked.why}.` : current.description)}</p>
          {rows && <p id="optSum" aria-live="polite">{changeLine(rows, ticks)}</p>}
          {error && (
            <p className="note bad" id="optErr" role="alert">
              {error}
            </p>
          )}
          <div className="acts">
            {rows && (
              <>
                <Btn small variant="ghost" id="optAll" title="Tick all (a)" onClick={all}>All</Btn>
                <Btn small variant="ghost" id="optNone" title="Untick all (n)" onClick={none}>None</Btn>
                <Btn small variant="ghost" id="optDefaults" title="Back to the defaults (d)" onClick={defaults}>Defaults</Btn>
              </>
            )}
            <div className="optend">
              <Btn id="optLeave" title="Leave without changing anything (q)" onClick={leave}>Cancel</Btn>
              {rows ? (
                <Btn variant="primary" id="optApply" title="Save these choices (i)" loading={busy} onClick={() => void confirm()}>
                  Install ({rows.filter((r) => tickOf(r, ticks)).length})
                </Btn>
              ) : (
                error && <Btn variant="primary" id="optRetry" onClick={load}>Retry</Btn>
              )}
            </div>
          </div>
          <p className="optkeys">↑↓ move · Space tick{armed && " · a all · n none · d defaults · i install · q leave"}</p>
        </div>
      </div>
    </dialog>
  );
}

export function OptionsWindow() {
  const open = useStore((s) => s.modal === "options");
  const ready = useStore((s) => s.loaded && s.live);
  useEffect(() => {
    if (ready) offerOptions().catch((e) => console.warn("options", e));
  }, [ready]);
  return open ? <OptionsForm /> : null;
}
