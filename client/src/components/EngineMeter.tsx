import { useEffect, useRef, useState } from "react";
import type { AccountUsage, EngineUsage } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { DEFAULT_ENGINE } from "../logic/engines";
import { scale } from "../logic/format";
import { accountNotes, bars, currentEngine, figure, noAccountLine, offCount, relative, servingAccount, shownEngines, stands, tone } from "../logic/left";
import { engineName } from "../logic/pool";
import { showStats } from "../store/actions";
import { currentThread, useCurrentProvider } from "../store/selectors";
import { useStore } from "../store/store";
import { IconArrowRight } from "./Icon";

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

const COLUMNS = [
  { key: "5h", head: "5 hours left" },
  { key: "7d", head: "Week left" },
  { key: "month", head: "Plan month used" },
];

function cell(a: AccountUsage, key: string, now: number) {
  const w = a.windows.find((x) => x.key === key && stands(x, now));
  if (!w) return null;
  if (key === "month") return <>{Math.round(w.used_pct)}%</>;
  return (
    <>
      {Math.max(0, Math.round(100 - w.used_pct))}%{w.resets_at !== null && (
        <small>
          <span className="ulw">resets </span>in {relative(w.resets_at - now)}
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
          <th>Account</th>
          {columns.map((c) => (
            <th key={c.key}>{c.head}</th>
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
                {on && <small>this conversation</small>}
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
    const resets = w.resets_at === null ? "" : `, ${w.key === "month" ? "renews" : "resets"} in ${relative(w.resets_at - now)}`;
    if (w.key === "month") return `month ${Math.round(w.used_pct)}% of the plan used${resets}`;
    const name = w.key === "5h" ? "5 hours" : w.key === "7d" ? "week" : w.key;
    return `${name} ${Math.max(0, Math.round(100 - w.used_pct))}% left${resets}`;
  });
  const signedIn = e.from === "sign_in" && a.state.kind !== "signed_out";
  const lines = [...(signedIn ? ["signed in on this computer"] : []), ...said, ...accountNotes(e, a, now).filter((n) => n !== above)];
  return <p className="uone">{lines.join(" · ")}</p>;
}

function Section({ e, current, active, mark }: { e: EngineUsage } & Omit<PanelProps, "list" | "note">) {
  const count = e.accounts.length;
  const total = count > 1 && e.left_pct !== null && !e.none_available ? ` of ${100 * count}%` : "";
  const sentence = e.left_pct === null || e.none_available ? "" : count > 1 ? `The week left of ${count} accounts, added up. 100% = one account's full week.` : "100% = one account's full week.";
  const why = e.none_available && count > 0 ? null : e.why;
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
      <div className="ufoot">Click to open Stats</div>
    </div>
  );
}

export function EngineDot({ family, hollow }: { family: string; hollow?: boolean }) {
  return <i className={`edot ${family}${hollow ? " hollow" : ""}`} title={engineName(family)} aria-hidden="true" />;
}

function EngineFigure({ e, on }: { e: EngineUsage; on: boolean }) {
  const off = offCount(e);
  const said = `${e.label}${on ? ", this conversation" : ""}: ${figure(e)}${e.why ? `, ${e.why}` : ""}. Open Stats`;
  return (
    <button type="button" className={`ueng${on ? " on" : ""}`} data-engine={e.key} data-status={e.status} aria-label={said} onClick={() => showStats(true, e.key)}>
      <EngineDot family={e.key} hollow={e.left_pct === null} />
      <span className="ename">
        {e.label}
        {e.none_available && ":"}
      </span>
      <b className={`uv ${tone(e)}`}>{figure(e)}</b>
      {off > 0 && <i className="uoff">{off} off</i>}
    </button>
  );
}

function ServingBox({ e, a, mark, reportsCache }: { e: EngineUsage; a: AccountUsage; mark?: AccountMark; reportsCache: boolean }) {
  const now = Date.now();
  const named = e.accounts.length > 1;
  const warm = named && mark?.framed === a.name;
  const next = named ? (mark?.next ?? null) : null;
  const out = e.out.find((o) => o.name === a.name && o.reason.kind !== "limit");
  const list = out ? [] : bars(a, now);
  if (!named && !list.length) return null;
  const tip = [warm ? mark?.frameTip : named && mark && reportsCache ? "cache cold" : "", next ? mark?.nextTip : ""].filter(Boolean).join(". ");
  return (
    <button
      type="button"
      className={`ua uacct${named ? " named on" : ""}${warm ? " warm" : ""}`}
      data-account={a.name ?? ""}
      data-active="true"
      data-warm={warm ? "true" : "false"}
      data-next={next ? "true" : "false"}
      aria-current="true"
      aria-label={`${a.name ?? e.label} usage, serving this conversation${tip ? `, ${tip}` : ""}. ${list.map((b) => `${b.label} ${b.left}% left`).join(", ")}`}
      onClick={() => showStats(true, e.key)}
    >
      {named && (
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
      )}
      {list.length > 0 && (
        <span className="uleft">
          {list.map((b) => (
            <span className="ubr" key={b.key}>
              <span className="ul">{b.label}</span>
              <span className={`ub${cls(b.used)}`}>
                <i style={{ width: `${b.left}%` }} />
              </span>
              <span className="up">{b.left}%</span>
            </span>
          ))}
        </span>
      )}
      {out && <span className="ul">{out.reason.kind === "signed_out" ? "signed out" : "not serving"}</span>}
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
  const reportsCache = (engine ?? DEFAULT_ENGINE) === DEFAULT_ENGINE;
  const cold = mark?.framed !== account?.name && mark && reportsCache ? "cache cold" : "";
  const note = mine && account && mine.accounts.length > 1 ? [cold, mark?.next ? mark.nextTip : ""].filter(Boolean).join(". ") : "";
  if (!shown.length) return null;
  return (
    <div className="uhead" id="uhead" onPointerEnter={(e) => setAt(spotUnder(e.currentTarget))} onPointerLeave={() => setAt(null)} onFocus={(e) => setAt(spotUnder(e.currentTarget))} onBlur={() => setAt(null)}>
      <div className={`uengs${shown.length > 1 ? " many" : ""}`}>
        {shown.map((e) => (
          <EngineFigure key={e.key} e={e} on={e.key === current?.key} />
        ))}
      </div>
      {mine && account && <ServingBox e={mine} a={account} mark={mark} reportsCache={reportsCache} />}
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
        aria-label={`Usage limits. ${shown.map((e) => `${e.label}: ${figure(e)}`).join(". ")}`}
        onClick={(e) => toggle(e.currentTarget)}
      >
        {shown.map((e) => (
          <span className={`ufam${e.key === current?.key ? " on" : ""}`} key={e.key} data-engine={e.key} data-status={e.status}>
            <EngineDot family={e.key} hollow={e.left_pct === null} />
            <span className="ename">
              {e.label}
              {e.none_available && ":"}
            </span>
            <b className={`uv ${tone(e)}`}>
              {e.left_pct !== null && !e.none_available ? (
                <>
                  {Math.round(e.left_pct)}%<span className="ulw"> left</span>
                </>
              ) : (
                figure(e)
              )}
            </b>
            {offCount(e) > 0 && <i className="uoff">{offCount(e)} off</i>}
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
