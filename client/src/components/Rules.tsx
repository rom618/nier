import { Fragment, useEffect, useState } from "react";
import type { ToldRule } from "../api/types";
import { COLUMNS, type Column, type Filters, type Sort, choicesOf, codingOf, nextSort, shownRules, sizeText, startPicks, stateText, toggleChoice } from "../logic/rules";
import { loadRules, saveRule } from "../store/rules";
import { useStore } from "../store/store";
import { CodingRules } from "./CodingRules";
import { Btn, MenuWrap, useMobile } from "./Primitives";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

const PHONE_COLUMNS: Column[] = ["order", "title"];

function useRules() {
  const [rules, setRules] = useState<ToldRule[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    loadRules()
      .then(setRules)
      .catch((e) => setError(`Could not read the rules: ${message(e)}`));
  }, []);
  const save = async (changes: { id: string; on: boolean }[]) => {
    try {
      let after = rules ?? [];
      for (const { id, on } of changes) after = await saveRule(id, on);
      const also = after.filter((r) => !changes.some((c) => c.id === r.id) && rules?.some((o) => o.id === r.id && o.on !== r.on));
      setNote(also.length ? `Also turned ${also[0].on ? "on" : "off"}: ${also.map((r) => r.title).join(", ")}` : null);
      setRules(after);
      setError(null);
    } catch (e) {
      setError(`Could not save: ${message(e)}`);
    }
  };
  return { rules, error, note, save };
}

interface HeadProps {
  column: Column;
  label: string;
  sort: Sort;
  kept: string[] | undefined;
  choices: string[] | null;
  onSort: () => void;
  onChoice: (value: string) => void;
}

function Head({ column, label, sort, kept, choices, onSort, onChoice }: HeadProps) {
  const sorted = sort.column === column;
  return (
    <th className={`c-${column}${sorted ? " srt" : ""}`} aria-sort={sorted ? (sort.desc ? "descending" : "ascending") : undefined}>
      <span className="thc">
        <button type="button" className="thsort" onClick={onSort}>
          {label}
          {sorted && <span aria-hidden="true">{sort.desc ? " \u2193" : " \u2191"}</span>}
        </button>
        {choices && (
          <MenuWrap
            menuClass={column === "size" || column === "state" ? "rfilter" : "left rfilter"}
            trigger={({ open, toggle }) => (
              <button type="button" className={`chevb${kept ? " on" : ""}`} aria-label={`Filter ${label}`} aria-expanded={open} onClick={toggle}>
                <i className="chev open" />
              </button>
            )}
          >
            {() =>
              choices.map((c) => (
                <button key={c} type="button" role="menuitemcheckbox" aria-checked={!kept || kept.includes(c)} onClick={() => onChoice(c)}>
                  <span>{c || "(nothing)"}</span>
                  <span className="ck">{"\u2713"}</span>
                </button>
              ))
            }
          </MenuWrap>
        )}
      </span>
    </th>
  );
}

interface RowProps {
  rule: ToldRule;
  narrow: boolean;
  editable: boolean;
  open: boolean;
  onOpen: () => void;
  onToggle: () => void;
  onAccept: () => void;
}

function OnCell({ rule, editable, onToggle }: Pick<RowProps, "rule" | "editable" | "onToggle">) {
  if (rule.always) return <span className="mut">always</span>;
  const can = editable && !rule.unavailable;
  return (
    <button type="button" role="checkbox" className={`tick${rule.on ? " on" : ""}`} aria-checked={rule.on} aria-label={rule.title} aria-disabled={can ? undefined : true} title={rule.unavailable?.why} onClick={() => can && onToggle()}>
      <span className="cb" />
    </button>
  );
}

function State({ rule }: { rule: ToldRule }) {
  const text = stateText(rule);
  if (!rule.unavailable && !rule.new_text) return <>{text}</>;
  return <span className={`tag${rule.new_text ? " rnew" : ""}`}>{text}</span>;
}

function Text({ rule, editable, onAccept }: Pick<RowProps, "rule" | "editable" | "onAccept">) {
  if (!rule.new_text) return <p className="txt">{rule.text}</p>;
  return (
    <div className="rtwo">
      <div>
        <b>In use</b>
        <p className="txt">{rule.text}</p>
      </div>
      <div>
        <b>New wording</b>
        <p className="txt">{rule.new_text}</p>
        {editable && (
          <Btn small onClick={onAccept}>
            Use it
          </Btn>
        )}
      </div>
    </div>
  );
}

function Row({ rule, narrow, editable, open, onOpen, onToggle, onAccept }: RowProps) {
  const off = !rule.always && !rule.on;
  return (
    <Fragment>
      <tr className={off ? "faint" : undefined} data-rule={rule.id}>
        {!narrow && (
          <td className="c-on">
            <OnCell rule={rule} editable={editable} onToggle={onToggle} />
          </td>
        )}
        <td className="c-order">
          <span className="optn">{rule.order}</span>
        </td>
        <td className="c-title">
          <button type="button" className="rname" aria-expanded={open} onClick={onOpen}>
            {rule.title}
          </button>
          {narrow && <span className="rsub">{off && !rule.unavailable ? `${rule.from}, off` : rule.from}</span>}
          {narrow && (rule.unavailable || rule.new_text) && (
            <span className="rsub">
              <State rule={rule} />
            </span>
          )}
        </td>
        {!narrow && (
          <>
            <td className="c-from">{rule.from}</td>
            <td className="c-size">{sizeText(rule.bytes)}</td>
            <td className="c-state">
              <State rule={rule} />
            </td>
          </>
        )}
      </tr>
      {open && (
        <tr className="rtext">
          <td colSpan={narrow ? PHONE_COLUMNS.length : COLUMNS.length}>
            <Text rule={rule} editable={editable} onAccept={onAccept} />
          </td>
        </tr>
      )}
    </Fragment>
  );
}

function RulesTable({ rules, editable, narrow, onSave }: { rules: ToldRule[]; editable: boolean; narrow: boolean; onSave: (id: string, on: boolean) => void }) {
  const [sort, setSort] = useState<Sort>({ column: "order", desc: false });
  const [filters, setFilters] = useState<Filters>({});
  const [open, setOpen] = useState<string | null>(null);
  const columns = COLUMNS.filter((c) => !narrow || PHONE_COLUMNS.includes(c.key));
  const list = shownRules(rules, narrow ? {} : filters, sort);
  return (
    <table className="rtbl">
      <thead>
        <tr>
          {columns.map(({ key, label }) => {
            const choices = narrow ? null : choicesOf(rules, key);
            return <Head key={key} column={key} label={label} sort={sort} kept={filters[key]} choices={choices} onSort={() => setSort((s) => nextSort(s, key))} onChoice={(v) => setFilters((f) => toggleChoice(f, key, v, choices ?? []))} />;
          })}
        </tr>
      </thead>
      <tbody>
        {list.map((r) => (
          <Row key={r.id} rule={r} narrow={narrow} editable={editable} open={open === r.id} onOpen={() => setOpen(open === r.id ? null : r.id)} onToggle={() => onSave(r.id, !r.on)} onAccept={() => onSave(r.id, true)} />
        ))}
        {!list.length && (
          <tr>
            <td className="rnone" colSpan={columns.length}>
              No rule matches these filters
            </td>
          </tr>
        )}
      </tbody>
    </table>
  );
}

function CodingCard({ coding, editable, onUse }: { coding: ToldRule[]; editable: boolean; onUse: (changes: { id: string; on: boolean }[]) => void }) {
  const [choosing, setChoosing] = useState(false);
  const use = (picks: string[]) => {
    setChoosing(false);
    onUse(coding.filter((r) => r.on !== picks.includes(r.id)).map((r) => ({ id: r.id, on: !r.on })));
  };
  return (
    <div className="rcard">
      <div className="setl">
        <b>Coding rules</b>
        <span>
          {coding.filter((r) => r.on).length} of {coding.length} chosen
        </span>
      </div>
      {editable && (
        <Btn small id="codingChoose" onClick={() => setChoosing(true)}>
          Choose
        </Btn>
      )}
      {choosing && <CodingRules rules={coding} initial={startPicks(coding)} onBack={() => setChoosing(false)} onUse={use} />}
    </div>
  );
}

export function Rules() {
  const narrow = useMobile();
  const readOnly = useStore((s) => s.readOnly);
  const phone = useStore((s) => s.phone);
  const editable = !narrow && !readOnly && !phone;
  const { rules, error, note, save } = useRules();
  return (
    <section className="view page" id="v-rules">
      <div className="pin wide">
        <div className="phead">
          <h2>Rules</h2>
        </div>
        {rules && <CodingCard coding={codingOf(rules)} editable={editable} onUse={(changes) => void save(changes)} />}
        <p className="rsum">When two rules disagree, the lower number wins.{!editable && " Change them at the computer."}</p>
        {error && (
          <p className="note bad" role="alert">
            {error}
          </p>
        )}
        {note && (
          <p className="rsum" role="status">
            {note}
          </p>
        )}
        {rules && <RulesTable rules={rules} editable={editable} narrow={narrow} onSave={(id, on) => void save([{ id, on }])} />}
      </div>
    </section>
  );
}
