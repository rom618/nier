import { type ReactNode, useState } from "react";
import type { PoolFamily, UsageView } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { currentEngine, ownEngines, poolFamilies } from "../logic/left";
import { type TipRow, byEngine, poolFigure, poolTone, engineName, engineSentence, familyFor, isEngine, pct, poolTipRows, poolWhy } from "../logic/pool";
import { useStore } from "../store/store";
import { EngineDot, EngineMeter, EngineStrip, useTapOpen } from "./EngineMeter";
import { type PlainKey, t } from "../lang";

export { EngineDot };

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

const note = (f: PoolFamily) => (f.why ? poolWhy(f.why) : undefined);

const COLUMNS: { label: PlainKey; value: (f: PoolFamily) => string; tone?: (f: PoolFamily) => string }[] = [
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
          <span className="ul">{t(c.label)}</span>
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

function PoolMeter({ family: f, families }: { family: PoolFamily; families: PoolFamily[] }) {
  const { tip, show, hide } = useTip();
  return (
    <>
      <button
        className="ua upool"
        id="upool"
        data-family={f.name}
        data-status={f.status}
        aria-label={t("Usage. {detail}", { detail: poolLabel(families, f.name) })}
        onPointerEnter={(e) => show(e.currentTarget, poolTipRows(f, families), note(f))}
        onPointerLeave={hide}
        onFocus={(e) => show(e.currentTarget, poolTipRows(f, families), note(f))}
        onBlur={hide}
      >
        <UsageGrid families={families} current={f.name} />
      </button>
      {tip && <UsageTip {...tip} />}
    </>
  );
}

export function UsageMeter({ usage, engine = null, provider = null, active = null, mark }: { usage: UsageView; engine?: string | null; provider?: string | null; active?: string | null; mark?: AccountMark }) {
  const families = poolFamilies(usage);
  const f = familyFor(families, engine, provider);
  return (
    <div className="umeter" id="umeter">
      {f && <PoolMeter family={f} families={families} />}
      <EngineMeter list={ownEngines(usage)} current={currentEngine(usage, engine, provider)} active={active} mark={mark} engine={engine} />
    </div>
  );
}

function PoolStrip({ family: f, families }: { family: PoolFamily; families: PoolFamily[] }) {
  const { at, strip, toggle } = useTapOpen();
  return (
    <>
      <button
        ref={strip}
        className="ustrip upool"
        id="ustrip"
        aria-label={t("Usage limits. {detail}", { detail: poolLabel(families, f.name) })}
        data-status={f.status}
        onClick={(e) => toggle(e.currentTarget)}
      >
        <span className="ufam">
          <span className="ul">{t("Today")}</span>
          {isEngine(f.name) && <EngineDot family={f.name} />}
          <b className="uv">{pct(f.today_pct)}</b>
        </span>
        {byEngine(families, (x) => x.name).map((x) => (
          <span className="ufam" key={x.name} data-family={x.name} data-status={x.status}>
            {engineMark(x.name)}
            <b className={`uv ${poolTone(x)}`}>{poolFigure(x)}</b>
          </span>
        ))}
      </button>
      {at && (
        <UsageTip rows={poolTipRows(f, families)} note={note(f)} x={8} y={at.top}>
          <UsageGrid families={families} current={f.name} names />
        </UsageTip>
      )}
    </>
  );
}

export function UsageStrip({ usage, engine = null, provider = null }: { usage: UsageView; engine?: string | null; provider?: string | null }) {
  const active = useStore((s) => (s.current === null ? null : (s.threadAccounts[s.current] ?? null)));
  const families = poolFamilies(usage);
  const f = familyFor(families, engine, provider);
  if (f) return <PoolStrip family={f} families={families} />;
  return <EngineStrip list={ownEngines(usage)} current={currentEngine(usage, engine, provider)} active={active} />;
}
