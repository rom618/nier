import { type FormEvent, type ReactNode, useState } from "react";
import type { ListenerView, Thread } from "../api/types";
import { type Draft, EVERY, type FieldError, type Source, draftOf, fieldError, formNote, submitLabel, tickOffered, ticked, toInput } from "../logic/listeners";
import { fail } from "../store/actions";
import { createListener, updateListener } from "../store/listeners";
import { Btn } from "./Primitives";
import { type PlainKey, t } from "../lang";

const SOURCES: { value: Source; label: PlainKey }[] = [
  { value: "webhook", label: "A webhook" },
  { value: "command", label: "A command" },
  { value: "file", label: "A file" },
];

const EFFECTS: { value: Draft["effect"]; label: PlainKey }[] = [
  { value: "prompt", label: "Send a prompt" },
  { value: "command", label: "Run a command" },
];

const PLACED = ["name", "target", "every_min", "field", "field_values", "effect_text"];

export function Seg<T>({ label, options, value, onChange, mini }: { label: string; options: { value: T; label: string }[]; value: T; onChange: (v: T) => void; mini?: boolean }) {
  return (
    <div className="hw">
      <span className="lft">{label}</span>
      <div className={mini ? "seg mini" : "seg"} role="group" aria-label={label}>
        {options.map((o) => (
          <button type="button" key={o.label} aria-pressed={o.value === value} onClick={() => onChange(o.value)}>
            {o.label}
          </button>
        ))}
      </div>
    </div>
  );
}

export function Why({ error, field }: { error: FieldError | null; field: string }): ReactNode {
  if (!error || error.field !== field) return null;
  return (
    <small className="bad" role="alert">
      {error.why}
    </small>
  );
}

/** Asked before a pasted secret is deleted, wherever the choice that deletes it is made. */
export function SecretGoes({ className, onKeep, onDelete }: { className: string; onKeep: () => void; onDelete: () => void }) {
  return (
    <div className={className} role="group" aria-label={t("Delete the pasted secret?")}>
      <div>{t("The pasted secret will be deleted.")}</div>
      <Btn small variant="ghost" onClick={onKeep}>
        {t("Keep")}
      </Btn>
      <Btn small variant="primary" onClick={onDelete}>
        {t("Delete")}
      </Btn>
    </div>
  );
}

type FieldsProps = { draft: Draft; change: (p: Partial<Draft>) => void; error: FieldError | null };

function SourceFields({ draft, change, error, editing }: FieldsProps & { editing: boolean }) {
  if (draft.source === "webhook")
    return (
      <>
        {!editing && <p className="lft">{t("Any site or script that can call an address. Nier gives you the address next.")}</p>}
        <div className="two">
          <label title={t("Leave empty to take every call. Works when the site sends JSON or a form")}>
            {t("Only when this field")}
            <input className="code" value={draft.field} onChange={(e) => change({ field: e.target.value })} />
            <Why error={error} field="field" />
          </label>
          <label title={t("Several values: separate them with commas")}>
            {t("is##condition")}
            <input className="code" value={draft.values} onChange={(e) => change({ values: e.target.value })} />
            <Why error={error} field="field_values" />
          </label>
        </div>
      </>
    );
  if (draft.source === "command")
    return (
      <>
        <label title={t("Something printed that was not there at the last check is a signal. Nothing printed is not.")}>
          {t("A signal is a new answer from")}
          <textarea className="code" rows={2} value={draft.command} onChange={(e) => change({ command: e.target.value })} />
          <Why error={error} field="target" />
        </label>
        <Seg mini label={t("Check every")} options={EVERY.map((e) => ({ value: e.min, label: t(e.label) }))} value={draft.every_min} onChange={(every_min) => change({ every_min })} />
        <Why error={error} field="every_min" />
      </>
    );
  return (
    <>
      <label title={t("A file, not a folder")}>
        {t("When this file appears or changes")}
        <input className="code" value={draft.file} onChange={(e) => change({ file: e.target.value })} />
        <Why error={error} field="target" />
      </label>
      <p className="lft">{draft.effect === "prompt" ? t("If the agent edits this file, it starts itself again.") : t("If the command changes this file, it will run again.")}</p>
    </>
  );
}

function EffectFields({ draft, change, error, thread }: FieldsProps & { thread: Thread }) {
  return (
    <>
      <Seg label={t("Then##listener")} options={EFFECTS.map((o) => ({ value: o.value, label: t(o.label) }))} value={draft.effect} onChange={(effect) => change({ effect })} />
      {draft.effect === "prompt" ? (
        <label>
          {t("Prompt, to \"{thread}\"", { thread: thread.title })}
          <textarea rows={3} value={draft.prompt} onChange={(e) => change({ prompt: e.target.value })} />
          <Why error={error} field="effect_text" />
        </label>
      ) : (
        <label title={t("What was received is in a file named by NIER_SIGNAL_FILE, never pasted in the command")}>
          {t("Command")}
          <textarea className="code" rows={2} value={draft.run} onChange={(e) => change({ run: e.target.value })} />
          <Why error={error} field="effect_text" />
        </label>
      )}
      {tickOffered(draft) && (
        <button type="button" role="checkbox" aria-checked={ticked(draft)} className={ticked(draft) ? "ltick on" : "ltick"} title={t("Without it, the agent reads the name, the time and the field above")} onClick={() => change({ with_text: !ticked(draft) })}>
          <i className="cb" />
          {t("Let the agent read what is received")}
        </button>
      )}
    </>
  );
}

export function ListenerForm({ listener, source, thread, onSaved, onCancel }: { listener: ListenerView | null; source: Source; thread: Thread; onSaved: (v: ListenerView) => void; onCancel: () => void }) {
  const [draft, setDraft] = useState(() => draftOf(listener, source));
  const [error, setError] = useState<FieldError | null>(null);
  const [busy, setBusy] = useState(false);
  const [asked, setAsked] = useState(false);
  const change = (p: Partial<Draft>) => setDraft((d) => ({ ...d, ...p }));
  const goes = !!listener?.secret_set && listener.proof === "pasted" && toInput(draft, listener).proof !== "pasted";
  const save = async () => {
    setAsked(false);
    setError(null);
    setBusy(true);
    try {
      const input = toInput(draft, listener);
      onSaved(listener ? await updateListener(listener.id, input) : await createListener(thread.id, input));
    } catch (err) {
      setError(fieldError(fail(err)));
      setBusy(false);
    }
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (goes) setAsked(true);
    else void save();
  };
  return (
    <form className="lpage" onSubmit={submit}>
      <div className="lsh">
        <b>{listener ? t("Edit listener") : t("Add a listener")}</b>
      </div>
      <div className="ibody lform">
        <label>
          {t("Name")}
          <input autoFocus={!listener} value={draft.name} onChange={(e) => change({ name: e.target.value })} />
          <Why error={error} field="name" />
        </label>
        <Seg label={t("Listen for")} options={SOURCES.map((o) => ({ value: o.value, label: t(o.label) }))} value={draft.source} onChange={(v) => change({ source: v })} />
        <SourceFields draft={draft} change={change} error={error} editing={!!listener} />
        <EffectFields draft={draft} change={change} error={error} thread={thread} />
        {error && !PLACED.includes(error.field) && (
          <p className="bad lft" role="alert">
            {error.why}
          </p>
        )}
      </div>
      {asked && goes && (
        <SecretGoes
          className="warnbox"
          onKeep={() => {
            setAsked(false);
            change({ source: "webhook" });
          }}
          onDelete={() => void save()}
        />
      )}
      <div className="lfoot">
        <p>{formNote(draft)}</p>
        <Btn small variant="ghost" onClick={onCancel}>
          {t("Cancel")}
        </Btn>
        <Btn small variant="primary" type="submit" loading={busy}>
          {submitLabel(draft, !!listener)}
        </Btn>
      </div>
    </form>
  );
}
