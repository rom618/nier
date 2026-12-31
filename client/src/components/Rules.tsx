import { Fragment, useEffect, useState } from "react";
import type { ToldRule, ToldRules } from "../api/types";
import { COLUMNS, type Column, type Filters, type Sort, changedToday, choicesOf, codingOf, fromText, nextSort, orderText, replacedEverywhere, ruleSize, shownRules, startPicks, stateText, tagged, toggleChoice } from "../logic/rules";
import { loadRules, plugRepo, saveRule, unplugRepo } from "../store/rules";
import { useStore } from "../store/store";
import { CodingRules } from "./CodingRules";
import { RepoCard } from "./RulesRepo";
import { Btn, MenuWrap, useMobile } from "./Primitives";
import { known, t, told } from "../lang";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

const PHONE_COLUMNS: Column[] = ["order", "title"];

function useRules() {
  const [view, setView] = useState<ToldRules | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const read = useStore((s) => s.rulesRead);
  useEffect(() => {
    loadRules()
      .then(setView)
      .catch((e) => setError(t("Could not read the rules: {error}", { error: message(e) })));
  }, [read]);
  const show = (after: ToldRules) => {
    setView(after);
    setError(null);
  };
  const save = async (changes: { id: string; on: boolean }[]) => {
    try {
      let after = view;
      for (const { id, on } of changes) after = await saveRule(id, on);
      if (!after) return;
      const also = after.rules.filter((r) => !changes.some((c) => c.id === r.id) && view?.rules.some((o) => o.id === r.id && o.on !== r.on && !r.replaced_by && !o.replaced_by));
      const list = also.map((r) => known(r.title)).join(", ");
      setNote(also.length ? (also[0].on ? t("Also turned on: {list}", { list }) : t("Also turned off: {list}", { list })) : null);
      show(after);
    } catch (e) {
      setError(t("Could not save: {error}", { error: message(e) }));
    }
  };
  const repo = { plug: (address: string) => plugRepo(address).then(show), unplug: () => unplugRepo().then(show) };
  return { view, error, note, save, repo };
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
              <button type="button" className={`chevb${kept ? " on" : ""}`} aria-label={t("Filter {column}", { column: label })} aria-expanded={open} onClick={toggle}>
                <i className="chev open" />
              </button>
            )}
          >
            {() =>
              choices.map((c) => (
                <button key={c} type="button" role="menuitemcheckbox" aria-checked={!kept || kept.includes(c)} onClick={() => onChoice(c)}>
                  <span>{c || t("(nothing)")}</span>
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
  if (rule.kind === "outside") return null;
  if (rule.always) return <span className="mut">{t("always##rule")}</span>;
  const can = editable && !rule.unavailable && !replacedEverywhere(rule);
  return (
    <button type="button" role="checkbox" className={`tick${rule.on ? " on" : ""}`} aria-checked={rule.on} aria-label={rule.title} aria-disabled={can ? undefined : true} title={rule.unavailable ? told(rule.unavailable.why_said, known(rule.unavailable.why)) : undefined} onClick={() => can && onToggle()}>
      <span className="cb" />
    </button>
  );
}

function State({ rule }: { rule: ToldRule }) {
  const text = stateText(rule);
  if (!tagged(rule)) return <>{text}</>;
  return <span className={`tag${rule.new_text || changedToday(rule.changed_at) ? " rnew" : ""}`}>{text}</span>;
}

function Text({ rule, editable, onAccept }: Pick<RowProps, "rule" | "editable" | "onAccept">) {
  // An outside rule's text is Nier's note about a file, not something an agent reads.
  const text = rule.kind === "outside" ? rule.text.split("\n").map(known).join("\n") : rule.text;
  if (!rule.new_text) return <p className="txt">{text}</p>;
  return (
    <div className="rtwo">
      <div>
        <b>{t("In use##rule")}</b>
        <p className="txt">{rule.text}</p>
      </div>
      <div>
        <b>{t("New wording")}</b>
        <p className="txt">{rule.new_text}</p>
        {editable && (
          <Btn small onClick={onAccept}>
            {t("Use it")}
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
          <span className="optn">{orderText(rule)}</span>
        </td>
        <td className="c-title">
          <button type="button" className="rname" aria-expanded={open} onClick={onOpen}>
            {rule.title}
          </button>
          {narrow && <span className="rsub">{off && !rule.unavailable && !replacedEverywhere(rule) ? t("{from}, off", { from: fromText(rule) }) : fromText(rule)}</span>}
          {narrow && tagged(rule) && (
            <span className="rsub">
              <State rule={rule} />
            </span>
          )}
        </td>
        {!narrow && (
          <>
            <td className="c-from">{fromText(rule)}</td>
            <td className="c-size">{ruleSize(rule)}</td>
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
            return <Head key={key} column={key} label={t(label)} sort={sort} kept={filters[key]} choices={choices} onSort={() => setSort((s) => nextSort(s, key))} onChoice={(v) => setFilters((f) => toggleChoice(f, key, v, choices ?? []))} />;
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
              {t("No rule matches these filters")}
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
    <div className="rcard" id="codingCard">
      <div className="setl">
        <b>{t("Coding rules")}</b>
        <span>
          {t("{n} of {total} chosen", { n: coding.filter((r) => r.on).length, total: coding.length })}
        </span>
      </div>
      {editable && (
        <Btn small id="codingChoose" onClick={() => setChoosing(true)}>
          {t("Choose")}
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
  const { view, error, note, save, repo } = useRules();
  return (
    <section className="view page" id="v-rules">
      <div className="pin wide">
        <div className="phead">
          <h2>{t("Rules")}</h2>
        </div>
        {view && <RepoCard repo={view.repo ?? null} rules={view.rules} editable={editable} onPlug={repo.plug} onUnplug={repo.unplug} />}
        {view && <CodingCard coding={codingOf(view.rules)} editable={editable} onUse={(changes) => void save(changes)} />}
        <p className="rsum">{t("When two rules disagree, the lower number wins.")}{!editable && ` ${t("Change them at the computer.")}`}</p>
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
        {view && <RulesTable rules={view.rules} editable={editable} narrow={narrow} onSave={(id, on) => void save([{ id, on }])} />}
      </div>
    </section>
  );
}
