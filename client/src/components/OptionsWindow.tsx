import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { CODING, type OptionRow, type Ticks, applyLabel, changeLine, formTitle, optionRows, savesOf, sections, seenOf, setEvery, tickOf } from "../logic/options";
import type { OptionView, ToldRule } from "../api/types";
import { loadRules, saveRule } from "../store/rules";
import { codingOf, startPicks } from "../logic/rules";
import { CodingRules } from "./CodingRules";
import { closeOptions, desktopApp, loadOptions, offerOptions, openedByItself, saveOptions } from "../store/options";
import { useStore } from "../store/store";
import { Btn } from "./Primitives";
import { t } from "../lang";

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
      {row.isNew && <span className="tag act optnew">{t("new##option")}</span>}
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
      .catch((e) => setError(t("Could not read the options: {error}", { error: message(e) })));
  };
  useEffect(load, []);
  return { rows: view && optionRows(view, { desktop: desktopApp(), notify }), error, setError, load };
}

/** Ticking Coding opens its list; what is picked there is saved with the form. */
function useCodingPicks(setTicks: (f: (t: Ticks) => Ticks) => void, setError: (e: string) => void) {
  const [list, setList] = useState<ToldRule[] | null>(null);
  const [open, setOpen] = useState(false);
  const [picks, setPicks] = useState<string[] | null>(null);
  const choose = () => {
    loadRules()
      .then((all) => {
        setList(codingOf(all.rules));
        setOpen(true);
      })
      .catch((e) => setError(t("Could not read the rules: {error}", { error: message(e) })));
  };
  const use = (chosen: string[]) => {
    setPicks(chosen);
    setTicks((t) => ({ ...t, [CODING]: chosen.length > 0 }));
    setOpen(false);
  };
  const save = async (ticked: boolean) => {
    if (!list || !picks || !ticked) return;
    for (const r of list) if (r.on !== picks.includes(r.id)) await saveRule(r.id, !r.on);
  };
  const edited = !!list && !!picks && list.some((r) => r.on !== picks.includes(r.id));
  const dialog = open && list && <CodingRules rules={list} initial={picks ?? startPicks(list)} onBack={() => setOpen(false)} onUse={use} />;
  return { choose, save, edited, dialog };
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
  const coding = useCodingPicks(setTicks, setError);
  useEffect(() => dialog.current?.showModal(), []);
  const loaded = rows !== null;
  useEffect(() => dialog.current?.querySelector<HTMLElement>("[data-option]")?.focus(), [loaded]);
  const close = () => {
    dialog.current?.close();
    closeOptions();
  };
  const leave = () => {
    close();
    // Not saved: the form is only offered once more.
    if (rows) void saveOptions(seenOf(rows)).catch(() => undefined);
  };
  const confirm = async () => {
    if (!rows || busy) return;
    setBusy(true);
    setError(null);
    try {
      await coding.save(rows.some((r) => r.id === CODING && tickOf(r, ticks)));
      await saveOptions(savesOf(rows, ticks));
      close();
    } catch (e) {
      setError(t("Could not save: {error}", { error: message(e) }));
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
  const edited = (rows ?? []).filter((r) => r.id === CODING && coding.edited && r.current && tickOf(r, ticks)).map((r) => r.id);
  const toggle = (r: OptionRow) => (r.id === CODING && !tickOf(r, ticks) ? coding.choose() : setTicks((t) => ({ ...t, [r.id]: !tickOf(r, t) })));
  return (
    <dialog className="optwin" id="options" ref={dialog} aria-labelledby="optTitle" onKeyDown={keys} onPointerDown={() => setArmed(true)} onCancel={(e) => e.preventDefault()}>
      <div className="page">
        <div className="pin">
          <div className="phead">
            <h2 id="optTitle">{rows ? formTitle(rows) : t("Options")}</h2>
          </div>
          {sections(rows ?? []).map((s) => (
            <div key={s.title} role="group" aria-label={s.title}>
              <h3 className="seth">{s.title}</h3>
              <div className="optrows">
                {s.rows.map((r) => (
                  <Choice key={r.id} row={r} on={tickOf(r, ticks)} onHighlight={() => setAt(r.id)} onToggle={() => toggle(r)} />
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
      <div className="optfoot">
        <div className="pin">
          <p id="optWhy">{current && (current.locked ? `${current.description}. ${current.locked.why}.` : current.description)}</p>
          {rows && <p id="optSum" aria-live="polite">{changeLine(rows, ticks, edited)}</p>}
          {error && (
            <p className="note bad" id="optErr" role="alert">
              {error}
            </p>
          )}
          <div className="acts">
            {rows && (
              <>
                <Btn small variant="ghost" id="optAll" title={t("Tick all (a)")} onClick={all}>{t("All")}</Btn>
                <Btn small variant="ghost" id="optNone" title={t("Untick all (n)")} onClick={none}>{t("None")}</Btn>
                <Btn small variant="ghost" id="optDefaults" title={t("Back to the defaults (d)")} onClick={defaults}>{t("Defaults")}</Btn>
              </>
            )}
            <div className="optend">
              <Btn id="optLeave" title={t("Leave without changing anything (q)")} onClick={leave}>{t("Cancel")}</Btn>
              {rows ? (
                <Btn variant="primary" id="optApply" title={t("Save these choices (i)")} loading={busy} onClick={() => void confirm()}>
                  {applyLabel(rows, ticks, edited)}
                </Btn>
              ) : (
                error && <Btn variant="primary" id="optRetry" onClick={load}>{t("Retry")}</Btn>
              )}
            </div>
          </div>
          <p className="optkeys">{t("↑↓ move · Space tick")}{armed && ` ${t("· a all · n none · d defaults · i save · q leave")}`}</p>
        </div>
      </div>
      {coding.dialog}
    </dialog>
  );
}

export function OptionsWindow() {
  const open = useStore((s) => s.modal === "options");
  const ready = useStore((s) => s.loaded && s.live);
  const lang = useStore((s) => s.lang);
  useEffect(() => {
    if (ready) offerOptions().catch((e) => console.warn("options", e));
  }, [ready]);
  return open ? <OptionsForm key={lang} /> : null;
}
