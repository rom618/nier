import { type ReactNode, useState } from "react";
import type { PoolFamily, UsageAccount, UsageView } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { DEFAULT_ENGINE } from "../logic/engines";
import { accountRows, poolFamilies } from "../logic/left";
import { scale } from "../logic/format";
import { type TipRow, byEngine, poolFigure, poolTone, engineName, engineSentence, familyFor, isEngine, pct, poolTipRows } from "../logic/pool";
import { IconArrowRight } from "./Icon";

const cls = (p: number) => (scale(p) === "good" ? "" : ` ${scale(p)}`);

export function barRows(a: UsageAccount) {
  const top = a.rows.filter((r) => r.l === "5h" || r.l === "7d");
  return top.length ? top : a.rows.slice(0, 2);
}

export function accountTipRows(list: UsageAccount[]): TipRow[] {
  return list.flatMap((a) => [
    ...a.rows.map((r) => ({
      key: a.name + r.l,
      b: `${list.length > 1 ? `${a.name} ` : ""}${r.l === "month" ? "billing month" : r.l}`,
      em: `${r.p}% ${r.l === "month" ? "of plan used" : "used"}`,
      span: r.r ? `${r.l === "month" ? "renews in" : "resets in"} ${r.r}` : "",
    })),
    ...(a.notes ?? []).map((note) => ({ key: a.name + note, b: a.name, em: note, span: "" })),
  ]);
}

export function EngineDot({ family }: { family: string }) {
  return <i className={`edot ${family}`} title={engineName(family)} aria-hidden="true" />;
}

const engineMark = (family: string) => (isEngine(family) ? <EngineDot family={family} /> : <span className="ul">{engineName(family)}</span>);

export function UsageTip({ rows, x, y, note, children }: { rows: TipRow[]; x: number; y: number; note?: string; children?: ReactNode }) {
  return (
    <div className="utip" id="utip" style={{ left: x, top: y }}>
      {note && <div className="unote" id="utipNote">{note}</div>}
      {children}
      {rows.map((r) => (
        <div className="ur" key={r.key}>
          <b>
            {r.engine && <EngineDot family={r.engine} />}
            {r.b}
          </b>
          <em>{r.em}</em>
          <span>{r.span}</span>
        </div>
      ))}
    </div>
  );
}

type Tip = { rows: TipRow[]; x: number; y: number; note?: string } | null;

function useTip() {
  const [tip, setTip] = useState<Tip>(null);
  const show = (el: HTMLElement, rows: TipRow[], note?: string) => {
    const r = el.getBoundingClientRect();
    setTip({ rows, x: Math.max(8, Math.min(r.left, window.innerWidth - 428)), y: r.bottom + 6, note });
  };
  return { tip, show, hide: () => setTip(null) };
}

function AccountsMeter({ usage, active, mark, reportsCache }: { usage: UsageAccount[]; active: string | null; mark?: AccountMark; reportsCache: boolean }) {
  const { tip, show, hide } = useTip();
  return (
    <div className="umeter" id="umeter">
      {usage.map((a) => {
        const warm = mark?.framed === a.name;
        const nxt = mark?.next === a.name;
        const tip = [warm ? mark.frameTip : a.name === active && mark && reportsCache ? "cache cold" : "", nxt ? mark.nextTip : ""].filter(Boolean).join(". ") || undefined;
        return (
          <button
            key={a.name}
            className={`ua${a.name === active ? " on" : ""}${warm ? " warm" : ""}${nxt ? " nxt" : ""}`}
            aria-label={`${a.name} usage${a.name === active ? ", serving this conversation" : ""}${tip ? `, ${tip}` : ""}`}
            aria-current={a.name === active ? "true" : undefined}
            data-active={a.name === active ? "true" : "false"}
            data-warm={warm ? "true" : "false"}
            data-next={nxt ? "true" : "false"}
            onPointerEnter={(e) => show(e.currentTarget, accountTipRows([a]), tip)}
            onPointerLeave={hide}
            onFocus={(e) => show(e.currentTarget, accountTipRows([a]), tip)}
            onBlur={hide}
          >
            <i className="adot" aria-hidden="true" />
            {nxt && (
              <span className="anx" aria-hidden="true">
                <IconArrowRight />
              </span>
            )}
            {a.name}
            {a.rows.length > 0 && (
              <span className="ubars">
                {barRows(a).map((r) => (
                  <span className="ubr" key={r.l}>
                    <span className={`ub${cls(r.p)}`}>
                      <i style={{ width: `${r.p}%` }} />
                    </span>
                    <span className="up">{r.p}%</span>
                  </span>
                ))}
              </span>
            )}
          </button>
        );
      })}
      {tip && <UsageTip {...tip} />}
    </div>
  );
}

const note = (f: PoolFamily) => f.why ?? undefined;

const COLUMNS: { label: string; value: (f: PoolFamily) => string; tone?: (f: PoolFamily) => string }[] = [
  { label: "Today", value: (f) => pct(f.today_pct) },
  { label: "Week", value: (f) => pct(f.week_pct) },
  { label: "Pool", value: poolFigure, tone: poolTone },
];

function UsageGrid({ families, current, names = false }: { families: PoolFamily[]; current: string; names?: boolean }) {
  const list = byEngine(families, (f) => f.name);
  const row = (f: PoolFamily) => `erow${f.name === current ? " on" : ""}`;
  return (
    <span className="ugrid">
      {names && (
        <span className="ustack unames">
          {list.map((f) => (
            <span className={row(f)} key={f.name}>
              {isEngine(f.name) && <EngineDot family={f.name} />}
              {engineName(f.name)}
            </span>
          ))}
        </span>
      )}
      {COLUMNS.map((c, i) => (
        <span className="ucol" key={c.label} data-col={c.label.toLowerCase()}>
          <span className="ul">{c.label}</span>
          <span className="ustack">
            {list.map((f) => (
              <span className={row(f)} key={f.name} data-family={f.name} data-status={f.status}>
                {i === 0 && !names && engineMark(f.name)}
                <b className={`uv ${c.tone?.(f) ?? ""}`}>{c.value(f)}</b>
              </span>
            ))}
          </span>
        </span>
      ))}
    </span>
  );
}

const poolLabel = (families: PoolFamily[], current: string) => byEngine(families, (x) => x.name).map((x) => engineSentence(x, x.name === current)).join(" ");

function PoolMeter({ family: f, families }: { family: PoolFamily | undefined; families: PoolFamily[] }) {
  const { tip, show, hide } = useTip();
  return (
    <div className="umeter" id="umeter">
      {f && (
        <button
          className="ua upool"
          id="upool"
          data-family={f.name}
          data-status={f.status}
          aria-label={`Usage. ${poolLabel(families, f.name)}`}
          onPointerEnter={(e) => show(e.currentTarget, poolTipRows(f, families), note(f))}
          onPointerLeave={hide}
          onFocus={(e) => show(e.currentTarget, poolTipRows(f, families), note(f))}
          onBlur={hide}
        >
          <UsageGrid families={families} current={f.name} />
        </button>
      )}
      {tip && <UsageTip {...tip} />}
    </div>
  );
}

export function UsageMeter({ usage, engine = null, provider = null, active = null, mark }: { usage: UsageView; engine?: string | null; provider?: string | null; active?: string | null; mark?: AccountMark }) {
  const families = poolFamilies(usage);
  if (families.length) return <PoolMeter family={familyFor(families, engine, provider)} families={families} />;
  return <AccountsMeter usage={accountRows(usage, Date.now())} active={active} mark={mark} reportsCache={(engine ?? DEFAULT_ENGINE) === DEFAULT_ENGINE} />;
}

export function UsageStrip({ usage, engine = null, provider = null }: { usage: UsageView; engine?: string | null; provider?: string | null }) {
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);
  const families = poolFamilies(usage);
  const f = familyFor(families, engine, provider);
  const accounts = accountRows(usage, Date.now());
  return (
    <>
      <button
        className={`ustrip${f ? " upool" : ""}`}
        id="ustrip"
        aria-label={f ? `Usage limits. ${poolLabel(families, f.name)}` : "Usage limits"}
        data-status={f?.status}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setTip({ x: 8, y: r.bottom + 6 });
          setTimeout(() => setTip(null), 4000);
        }}
      >
        {f ? (
          <>
            <span className="ufam">
              <span className="ul">Today</span>
              {isEngine(f.name) && <EngineDot family={f.name} />}
              <b className="uv">{pct(f.today_pct)}</b>
            </span>
            {byEngine(families, (x) => x.name).map((x) => (
              <span className="ufam" key={x.name} data-family={x.name} data-status={x.status}>
                {engineMark(x.name)}
                <b className={`uv ${poolTone(x)}`}>{poolFigure(x)}</b>
              </span>
            ))}
          </>
        ) : (
          accounts.flatMap((a) =>
            a.rows.length === 0 && a.notes
              ? [
                  <span key={a.name} className="ul">
                    {a.name}
                  </span>,
                ]
              : barRows(a).map((r) => (
                  <span key={a.name + r.l} className={`ub${cls(r.p)}`}>
                    <i style={{ width: `${r.p}%` }} />
                  </span>
                )),
          )
        )}
      </button>
      {tip && (
        <UsageTip rows={f ? poolTipRows(f, families) : accountTipRows(accounts)} note={f ? note(f) : undefined} {...tip}>
          {f && <UsageGrid families={families} current={f.name} names />}
        </UsageTip>
      )}
    </>
  );
}
