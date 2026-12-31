import { useEffect, useRef, useState } from "react";
import type { AccountUsage, EngineUsage } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { DEFAULT_ENGINE } from "../logic/engines";
import { percent, scale } from "../logic/format";
import { accountNotes, currentEngine, figure, fiveHoursLeft, noAccountLine, nothingLeft, offCount, relative, servingAccount, shownEngines, stands, tone } from "../logic/left";
import { engineName } from "../logic/pool";
import { showStats } from "../store/actions";
import { currentThread, useCurrentProvider } from "../store/selectors";
import { useStore } from "../store/store";
import { IconArrowRight } from "./Icon";
import { t, type PlainKey, known, told } from "../lang";
import { T } from "../lang/T";

const cls = (used: number) => (scale(used) === "good" ? "" : ` ${scale(used)}`);

interface Spot {
  top: number;
  right: number;
}

interface PanelProps {
  list: EngineUsage[];
  current: string | undefined;
  active: string | null;
  mark?: AccountMark;
  note?: string;
}

const COLUMNS: { key: string; head: PlainKey }[] = [
  { key: "5h", head: "5 hours left" },
  { key: "7d", head: "Week left" },
  { key: "month", head: "Plan month used" },
];

function cell(a: AccountUsage, key: string, now: number) {
  const w = a.windows.find((x) => x.key === key && stands(x, now));
  if (!w) return null;
  if (key === "month") return <>{percent(Math.round(w.used_pct))}</>;
  return (
    <>
      {percent(Math.max(0, Math.round(100 - w.used_pct)))}{w.resets_at !== null && (
        <small>
          <T k="<w>resets </w>in {time}" v={{ time: relative(w.resets_at - now) }} tags={{ w: (word) => <span className="ulw">{word}</span> }} />
        </small>
      )}
    </>
  );
}

function AccountTable({ e, serving, mark }: { e: EngineUsage; serving: AccountUsage | undefined; mark?: AccountMark }) {
  const now = Date.now();
  const columns = COLUMNS.filter((c) => e.accounts.some((a) => a.windows.some((w) => w.key === c.key)));
  return (
    <table>
      <thead>
        <tr>
          <th>{t("Account")}</th>
          {columns.map((c) => (
            <th key={c.key}>{t(c.head)}</th>
          ))}
        </tr>
      </thead>
      <tbody>
        {e.accounts.map((a) => {
          const on = a === serving;
          const notes = accountNotes(e, a, now);
          const gone = e.out.some((o) => o.name === a.name);
          return (
            <tr key={a.name} data-account={a.name} className={`${on ? "on" : ""}${gone ? " gone" : ""}`}>
              <td>
                {a.name}
                {on && <small>{t("this conversation")}</small>}
                {on && !gone && mark?.framed === a.name && <small>{mark.frameTip}</small>}
              </td>
              {gone || a.windows.length === 0 ? (
                <td colSpan={columns.length}>{notes.join(" · ")}</td>
              ) : (
                columns.map((c) => <td key={c.key}>{cell(a, c.key, now)}</td>)
              )}
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function SingleAccount({ e, a, said: above }: { e: EngineUsage; a: AccountUsage; said: string | null }) {
  const now = Date.now();
  const windows = e.out.length ? [] : a.windows.filter((w) => stands(w, now));
  const said = windows.map((w) => {
    const resets = w.resets_at === null ? "" : `, ${t(w.key === "month" ? "renews in {time}" : "resets in {time}", { time: relative(w.resets_at - now) })}`;
    if (w.key === "month") return t("month {n}% of the plan used", { n: Math.round(w.used_pct) }) + resets;
    const name = w.key === "5h" ? t("5 hours") : w.key === "7d" ? t("week") : w.key;
    return t("{window} {n}% left", { window: name, n: Math.max(0, Math.round(100 - w.used_pct)) }) + resets;
  });
  const signedIn = e.from === "sign_in" && a.state.kind !== "signed_out";
  const lines = [...(signedIn ? [t("signed in on this computer")] : []), ...said, ...accountNotes(e, a, now).filter((n) => n !== above)];
  return <p className="uone">{lines.join(" · ")}</p>;
}

function Section({ e, current, active, mark }: { e: EngineUsage } & Omit<PanelProps, "list" | "note">) {
  const count = e.accounts.length;
  const total = count > 1 && e.left_pct !== null && !e.none_available ? ` ${t("of {n}%", { n: 100 * count })}` : "";
  const sentence = e.left_pct === null || e.none_available ? "" : count > 1 ? `${t("The week left of {n} accounts, added up.", { n: count })} ${t("100% = one account's full week")}.` : `${t("100% = one account's full week")}.`;
  const why = (e.none_available && count > 0) || !e.why ? null : told(e.why_said, known(e.why));
  return (
    <section data-engine={e.key}>
      <div className="uph">
        <EngineDot family={e.key} hollow={e.left_pct === null} />
        <b>{e.label}</b>
        <em className={tone(e)}>
          {figure(e)}
          {total}
        </em>
      </div>
      {sentence && <p>{sentence}</p>}
      {why && <p className={`uwhy ${tone(e)}`}>{why}</p>}
      {count > 1 && <AccountTable e={e} serving={e.key === current ? servingAccount(e, active) : undefined} mark={mark} />}
      {count === 1 && <SingleAccount e={e} a={e.accounts[0]} said={why} />}
    </section>
  );
}

function UsagePanel({ at, note, list, ...rest }: PanelProps & { at: Spot }) {
  return (
    <div className="utip upanel" id="utip" style={at}>
      {note && <div className="unote" id="utipNote">{note}</div>}
      {list.map((e) => (
        <Section key={e.key} e={e} {...rest} />
      ))}
      <div className="ufoot">{t("Click to open Stats")}</div>
    </div>
  );
}

export function EngineDot({ family, hollow }: { family: string; hollow?: boolean }) {
  return <i className={`edot ${family}${hollow ? " hollow" : ""}`} title={engineName(family)} aria-hidden="true" />;
}

function FiveHours({ left }: { left: number | null }) {
  return (
    <span className="u5h">
      {left !== null && (
        <>
          <span className="ul">{t("5 h")}</span>
          <span className={`ub${cls(100 - left)}`}>
            <i style={{ width: `${left}%` }} />
          </span>
          <span className="up">{percent(left)}</span>
        </>
      )}
    </span>
  );
}

function EngineFigure({ e, on, five, wide }: { e: EngineUsage; on: boolean; five: number | null; wide: boolean }) {
  const off = offCount(e);
  const why = e.why ? told(e.why_said, known(e.why)) : "";
  const figures = [figure(e), five === null ? "" : t("5 hours {n}% left", { n: five }), why].filter(Boolean).join(", ");
  const values = { engine: e.label, figure: figures };
  const said = on ? t("{engine}, this conversation: {figure}. Open Stats", values) : t("{engine}: {figure}. Open Stats", values);
  return (
    <button type="button" className={`ueng${on ? " on" : ""}`} data-engine={e.key} data-status={e.status} aria-label={said} onClick={() => showStats(true, e.key)}>
      <EngineDot family={e.key} hollow={e.left_pct === null} />
      <span className="ename">
        {e.label}
        {e.none_available && figure(e) !== nothingLeft() && ":"}
      </span>
      <b className={`uv ${tone(e)}`}>{figure(e)}</b>
      {off > 0 && <i className="uoff">{t("{n} off", { n: off })}</i>}
      {wide && <FiveHours left={five} />}
    </button>
  );
}

/** With several accounts, which one serves the conversation. */
function ServingBox({ e, a, mark, reportsCache }: { e: EngineUsage; a: AccountUsage; mark?: AccountMark; reportsCache: boolean }) {
  const warm = mark?.framed === a.name;
  const next = mark?.next ?? null;
  const out = e.out.find((o) => o.name === a.name && o.reason.kind !== "limit");
  const tip = [warm ? mark?.frameTip : mark && reportsCache ? t("cache cold") : "", next ? mark?.nextTip : ""].filter(Boolean).join(". ");
  return (
    <button
      type="button"
      className={`ua uacct on${warm ? " warm" : ""}`}
      data-account={a.name ?? ""}
      data-active="true"
      data-warm={warm ? "true" : "false"}
      data-next={next ? "true" : "false"}
      aria-current="true"
      aria-label={tip ? t("{name} usage, serving this conversation, {tip}", { name: a.name ?? e.label, tip }) : t("{name} usage, serving this conversation", { name: a.name ?? e.label })}
      onClick={() => showStats(true, e.key)}
    >
      <span className="aname">
        {a.name}
        {next && (
          <>
            <span className="anx" aria-hidden="true">
              <IconArrowRight />
            </span>
            <span className="anext">{next}</span>
          </>
        )}
      </span>
      {out && <span className="ul">{out.reason.kind === "signed_out" ? t("signed out") : t("not serving")}</span>}
    </button>
  );
}

function spotUnder(el: HTMLElement): Spot {
  const r = el.getBoundingClientRect();
  return { top: r.bottom + 6, right: Math.max(8, window.innerWidth - r.right) };
}

interface MeterProps {
  list: EngineUsage[];
  current: EngineUsage | undefined;
  active: string | null;
  mark?: AccountMark;
  engine: string | null;
}

export function EngineMeter({ list, current, active, mark, engine }: MeterProps) {
  const [at, setAt] = useState<Spot | null>(null);
  const shown = shownEngines(list, current?.key);
  const mine = current && !current.pool && !current.none_available ? current : undefined;
  const account = servingAccount(mine, active);
  const fives = shown.map((e) => fiveHoursLeft(e, e.key === current?.key ? active : null, Date.now()));
  const reportsCache = (engine ?? DEFAULT_ENGINE) === DEFAULT_ENGINE;
  const cold = mark?.framed !== account?.name && mark && reportsCache ? t("cache cold") : "";
  const note = mine && account && mine.accounts.length > 1 ? [cold, mark?.next ? mark.nextTip : ""].filter(Boolean).join(". ") : "";
  if (!shown.length) return null;
  return (
    <div className="uhead" id="uhead" onPointerEnter={(e) => setAt(spotUnder(e.currentTarget))} onPointerLeave={() => setAt(null)} onFocus={(e) => setAt(spotUnder(e.currentTarget))} onBlur={() => setAt(null)}>
      <div className={`uengs${shown.length > 1 ? " many" : ""}`}>
        {shown.map((e, i) => (
          <EngineFigure key={e.key} e={e} on={e.key === current?.key} five={fives[i]} wide={fives.some((f) => f !== null)} />
        ))}
      </div>
      {mine && account && mine.accounts.length > 1 && <ServingBox e={mine} a={account} mark={mark} reportsCache={reportsCache} />}
      {at && <UsagePanel at={at} list={list} current={current?.key} active={active} mark={mark} note={note || undefined} />}
    </div>
  );
}

/** A tap on the strip opens its panel until the next tap; a scroll inside it is not one. */
export function useTapOpen() {
  const [at, setAt] = useState<Spot | null>(null);
  const strip = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!at) return;
    const close = (ev: MouseEvent) => {
      if (!strip.current?.contains(ev.target as Node)) setAt(null);
    };
    document.addEventListener("click", close);
    return () => document.removeEventListener("click", close);
  }, [at]);
  const toggle = (el: HTMLElement) => setAt(at ? null : { top: el.getBoundingClientRect().bottom + 6, right: 8 });
  return { at, strip, toggle };
}

export function EngineStrip({ list, current, active, mark }: Omit<MeterProps, "engine">) {
  const { at, strip, toggle } = useTapOpen();
  const shown = shownEngines(list, current?.key);
  if (!shown.length) return null;
  return (
    <>
      <button
        ref={strip}
        type="button"
        className="ustrip uown"
        id="ustrip"
        data-count={shown.length}
        aria-label={t("Usage limits. {detail}", { detail: shown.map((e) => t("{name}: {state}", { name: e.label, state: figure(e) })).join(". ") })}
        onClick={(e) => toggle(e.currentTarget)}
      >
        {shown.map((e) => (
          <span className={`ufam${e.key === current?.key ? " on" : ""}`} key={e.key} data-engine={e.key} data-status={e.status}>
            <EngineDot family={e.key} hollow={e.left_pct === null} />
            <span className="ename">
              {e.label}
              {e.none_available && figure(e) !== nothingLeft() && ":"}
            </span>
            <b className={`uv ${tone(e)}`}>
              {e.left_pct !== null && !e.none_available ? (
                <T k="{n}%<w> left</w>" v={{ n: Math.round(e.left_pct) }} tags={{ w: (word) => <span className="ulw">{word}</span> }} />
              ) : (
                figure(e)
              )}
            </b>
            {offCount(e) > 0 && <i className="uoff">{t("{n} off", { n: offCount(e) })}</i>}
          </span>
        ))}
      </button>
      {at && <UsagePanel at={at} list={list} current={current?.key} active={active} mark={mark} />}
    </>
  );
}

export function NoAccountLine() {
  const usage = useStore((s) => s.usage);
  const engine = useStore((s) => currentThread(s)?.thread.engine ?? null);
  const provider = useCurrentProvider();
  const line = usage.off || engine === null ? null : noAccountLine(currentEngine(usage, engine, provider), Date.now());
  if (!line) return null;
  return (
    <div className="sysline bad" role="status" id="noAccount">
      {line}
    </div>
  );
}
