import { Fragment, type ReactNode, useEffect, useRef, useState } from "react";
import type { StatsAccountUse, StatsDay, StatsGroup, StatsModel, StatsPage, StatsPlan } from "../api/types";
import { scaleVar, tok } from "../logic/format";
import { type DaySlice, byEngine, capText, daySlices, engineName, forecastText, modelColors, modelName, pct, poolLine, sizeOf, sumKnown, topicModels } from "../logic/pool";
import { refreshStats } from "../store/actions";
import { useStore } from "../store/store";
import { EngineDot } from "./UsageMeter";

const SHADES = [100, 62, 80, 45];
const PENDING_TRIES = 20;

function resetText(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function dayText(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

const unitOf = (currency: string | null) => (currency === "€ excl. tax" ? "€" : (currency ?? ""));

const fixed = (x: number | null, digits: number) => (x === null ? "" : x.toFixed(digits));

const percent = (x: number | null) => (x === null ? "" : pct(x));

const amount = (x: number | null, currency: string | null) => (x === null ? "" : `${x.toFixed(2)}${currency ? ` ${currency}` : ""}`);

const joined = (parts: string[]) => parts.filter(Boolean).join(", ");

const nameOf = (a: StatsAccountUse, i: number) => a.label ?? `Account ${i + 1}`;

const counted = (n: number | null | undefined) => (n == null ? "" : ` ${tok(n)}`);

const count = (n: number | null | undefined) => (n == null ? "" : tok(n));

function TopicRow({ name, bar, num, eur, warm }: { name: string; bar: ReactNode; num: string; eur: string; warm: string }) {
  return (
    <div className="srow">
      <span className="nm">{name}</span>
      <span className="mod">{bar}</span>
      <span className="num">{num}</span>
      <span className="eur">{eur}</span>
      <span className="eur wm">{warm}</span>
    </div>
  );
}

function Plain({ width, color }: { width: number; color: string }) {
  return (
    <div className="split" style={{ width: `${width}%` }}>
      <i style={{ width: "100%", background: color }} />
    </div>
  );
}

function ModelBar({ models, width, colors, unit }: { models: StatsModel[]; width: number; colors: Record<string, string>; unit: string }) {
  const size = (m: StatsModel) => m.eur ?? m.pct ?? m.tokens ?? 0;
  const total = models.reduce((s, m) => s + size(m), 0);
  const label = models.map((m) => joined([`${modelName(m.model)}${m.pct === null ? "" : ` ${pct(m.pct)}`}${counted(m.tokens)}`, amount(m.eur, unit)])).join("; ");
  return (
    <div className="split" style={{ width: `${width}%` }} role="img" aria-label={label} title={label}>
      {models.map((m) => (
        <i key={m.model} style={{ width: `${total > 0 ? (size(m) / total) * 100 : 0}%`, background: colors[m.model] }} />
      ))}
    </div>
  );
}

function DayBar({ slices, width, unit }: { slices: DaySlice[]; width: number; unit: string }) {
  const total = slices.reduce((s, x) => s + sizeOf(x), 0);
  return (
    <div className="split" style={{ width: `${width}%` }}>
      {slices.map((x, i) => (
        <i
          key={x.name}
          title={joined([`${x.name}${x.pct === null ? "" : ` ${pct(x.pct)}`}${counted(x.tokens)}`, amount(x.eur, unit)])}
          style={{ width: `${total > 0 ? (sizeOf(x) / total) * 100 : 0}%`, background: x.outside ? "color-mix(in srgb,var(--text-muted) 40%,var(--track))" : `color-mix(in srgb,var(--accent) ${SHADES[i % SHADES.length]}%,var(--track))` }}
        />
      ))}
    </div>
  );
}

const resets = (ms: number | null) => (ms === null ? "" : `resets ${resetText(ms)}`);

function AccountRows({ id, head, currency, rows }: { id: string; head: string; currency: string | null; rows: { name: string; when: string; num: string; eur: string }[] }) {
  return (
    <div className="accts" id={id}>
      <div className="srow shead">
        <span>{head}</span>
        <span />
        <span className="num">%</span>
        <span className="eur">{unitOf(currency)}</span>
        <span className="eur wm" />
      </div>
      {rows.map((r) => (
        <TopicRow key={r.name} name={r.name} bar={<span className="when">{r.when}</span>} num={r.num} eur={r.eur} warm="" />
      ))}
    </div>
  );
}

function Week({ g }: { g: StatsGroup }) {
  if (g.accounts.length > 1) return <AccountRows id="weekCard" head="This week's limits" currency={g.currency} rows={g.accounts.map((a, i) => ({ name: nameOf(a, i), when: resets(a.week_resets_ms), num: fixed(a.week_pct, 1), eur: fixed(a.week_eur, 2) }))} />;
  const one = g.accounts[0];
  const share = one ? one.week_pct : g.week_pct;
  if (share === null) return null;
  const last7 = sumKnown(g.days, (d) => d.pct);
  const phrase = one ? joined(["of this week's limit used", resets(one.week_resets_ms), amount(one.week_eur, g.currency)]) : joined(["of an account used since Monday", amount(g.week_eur, g.currency)]);
  const rest = one ? "" : `${g.days.length > 0 && last7 !== null ? `. Last 7 days ${pct(last7)}` : ""}${g.today_pct === null ? "" : `. Today ${joined([pct(g.today_pct), amount(g.today_eur, g.currency)])}`}`;
  return (
    <div id="weekCard">
      <div className="sum">
        <b>{pct(share)}</b>
        <span>
          {phrase}
          {rest}
        </span>
      </div>
    </div>
  );
}

function shownDays(days: StatsDay[]) {
  const known = (of: "pct" | "eur") => days.some((d) => d[of] !== null || d.topics.some((t) => t[of] !== null));
  const shown = (d: StatsDay, of: "pct" | "eur", any: boolean) => d[of] ?? (d.topics.length ? sumKnown(d.topics, (t) => t[of]) : any ? 0 : null);
  const [anyPct, anyEur] = [known("pct"), known("eur")];
  return days.map((d) => ({ ...d, shownPct: shown(d, "pct", anyPct), shownEur: shown(d, "eur", anyEur) }));
}

function Days({ g }: { g: StatsGroup }) {
  if (!g.days.length) return null;
  const whole = g.days.every((d) => d.pct !== null);
  const days = shownDays(g.days);
  const byPct = days.some((d) => d.shownPct !== null);
  const sized = (d: (typeof days)[number]) => (byPct ? d.shownPct : d.shownEur);
  const max = Math.max(byPct ? 1 : 0.01, ...days.map((d) => sized(d) ?? 0));
  return (
    <div id="dayTable">
      <div className="srow shead">
        <span>{whole ? "Last 7 days" : "Last 7 days, Nier only"}</span>
        <span />
        <span className="num">%</span>
        <span className="eur">{unitOf(g.currency)}</span>
        <span className="eur wm" />
      </div>
      {days.map((d) => {
        const slices = daySlices(d);
        const value = sized(d);
        const width = ((value ?? 0) / max) * 100;
        const bar = value === null ? null : slices.length ? <DayBar slices={slices} width={width} unit={unitOf(g.currency)} /> : <Plain width={width} color={scaleVar(value)} />;
        return (
          <div className="dday" key={d.ts} data-ts={d.ts}>
            <TopicRow name={dayText(d.ts)} bar={bar} num={fixed(d.shownPct, 1)} eur={fixed(d.shownEur, 2)} warm="" />
            {slices.length > 0 && (
              <div className="srow dtopics">
                <span />
                <p>
                  {slices.map((x) => (
                    <span key={x.name} className={x.outside ? "dout" : undefined} title={amount(x.eur, g.currency) || undefined}>
                      {x.name} {percent(x.pct)}
                    </span>
                  ))}
                </p>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

function SharedCard({ g }: { g: StatsGroup }) {
  const s = g.shared;
  if (!s) return null;
  return (
    <div id="poolCard" className="sum month" data-status={s.status}>
      <i className={`pdot ${s.status}`} aria-hidden="true" />
      <span>
        {poolLine(s)}. {s.why ? `${s.why[0].toUpperCase()}${s.why.slice(1)}. ` : ""}
        {forecastText(s)}
        {s.caps.length ? ` Your caps: ${s.caps.map(capText).join(", ")}.` : " No cap on you."}
      </span>
    </div>
  );
}

const monthShare = (plan: StatsPlan | null) => (plan && plan.month_used !== null && plan.capacity ? (plan.month_used / plan.capacity) * 100 : null);

const renews = (plan: StatsPlan | null) => (plan?.month_end_ms ? `renews ${dayText(plan.month_end_ms)}` : "");

function PlanCard({ g }: { g: StatsGroup }) {
  if (g.accounts.every((a) => monthShare(a.plan) === null)) return null;
  if (g.accounts.length > 1) return <AccountRows id="monthCard" head="This billing month's plan used" currency={null} rows={g.accounts.map((a, i) => ({ name: nameOf(a, i), when: renews(a.plan), num: fixed(monthShare(a.plan), 1), eur: "" }))} />;
  const plan = g.accounts[0].plan!;
  return (
    <div id="monthCard" className="sum month">
      <b>{percent(monthShare(plan))}</b>
      <span>
        {joined([`of this billing month's plan used (${percent(plan.month_used)} of ${percent(plan.capacity)} of a week)`, renews(plan)])}
        {!!plan.bonus && `. Early weekly resets added ${pct(plan.bonus)} free, so it can pass 100%`}
      </span>
    </div>
  );
}

function Topics({ g }: { g: StatsGroup }) {
  const unit = unitOf(g.currency);
  const byEur = g.topics.some((t) => t.eur !== null);
  const sized = (t: StatsGroup["topics"][number]) => (byEur ? t.eur : t.pct);
  const max = Math.max(0.01, ...g.topics.map((t) => sized(t) ?? 0));
  const labels = topicModels(g.topics);
  const colors = modelColors(labels);
  const warm = g.warm_eur ?? (g.topics.length || g.shared ? sumKnown(g.topics, (t) => t.warm_eur) : null);
  const conversations = g.topics.length || g.shared ? sumKnown(g.topics, (t) => t.conversations) : null;
  return (
    <>
      <div className="sech">
        <h3>Topics</h3>
        {labels.length > 0 && (
          <div className="legend" id="modelLegend">
            {labels.map((l) => (
              <span key={l} style={{ "--c": colors[l] } as React.CSSProperties}>
                {modelName(l)}
              </span>
            ))}
          </div>
        )}
      </div>
      <p className="note" id="topicNote">
        {engineName(g.key)}, {g.shared ? "since Monday" : g.accounts.length ? "since the last reset" : "last 7 days"}
        {conversations !== null && `, ${conversations} conversations`}
      </p>
      <div id="topicTable">
        <div className="srow shead">
          <span>Topic</span>
          <span />
          <span className="num">%</span>
          <span className="eur">{unit}</span>
          <span className="eur wm">warm-up {unit}</span>
        </div>
        {g.topics.map((t) => {
          const value = sized(t);
          const width = ((value ?? 0) / max) * 100;
          const bar = value === null ? null : t.models ? <ModelBar models={t.models} width={width} colors={colors} unit={unit} /> : <Plain width={width} color="var(--accent)" />;
          return <TopicRow key={t.name} name={t.name} bar={bar} num={fixed(t.pct, 1)} eur={fixed(t.eur, 2)} warm={fixed(t.warm_eur, 2)} />;
        })}
        {g.outside.map((o) => (
          <div className="srow outside" key={o.label} data-outside={o.label}>
            <span className="nm" title={o.hint}>
              {o.label}
            </span>
            <span />
            <span className="num">{fixed(o.pct, 1)}</span>
            <span className="eur">{fixed(o.eur, 2)}</span>
            <span className="wm" />
          </div>
        ))}
        {(g.total_pct !== null || g.total_eur !== null) && (
          <div className="srow total">
            <span className="nm">Total</span>
            <span />
            <span className="num">{fixed(g.total_pct, 1)}</span>
            <span className="eur">{fixed(g.total_eur, 2)}</span>
            <span className="eur wm">{fixed(warm, 2)}</span>
          </div>
        )}
        {g.warm_pct !== null && (
          <p className="note" id="warmNote">
            Warming cost {joined([pct(g.warm_pct), amount(g.warm_eur, g.currency)])}. Cold rebuilds it avoided would have cost about {joined([pct(g.warm_pct * 2.4), amount(g.warm_eur === null ? null : g.warm_eur * 2.4, g.currency)])}.
          </p>
        )}
      </div>
    </>
  );
}

function LedgerMonth({ plan, currency, name }: { plan: StatsPlan; currency: string | null; name: string | null }) {
  const net = plan.net_eur;
  const rows: [string, string][] = [
    ["Price", amount(plan.price_eur, currency)],
    ["Capacity", plan.capacity === null ? "" : `${plan.capacity.toFixed(2)}%`],
    ["Rate", plan.rate === null ? "" : `${plan.rate.toFixed(4)} ${currency ?? ""} per %`],
    ["Used", joined([plan.used === null ? "" : `${plan.used.toFixed(2)}%`, amount(plan.used_eur, currency)])],
    ["Used so far", percent(plan.month_used)],
    ["Bonus from free resets", plan.bonus === null ? "" : `+${plan.bonus.toFixed(2)}%`],
    ["Unused at reset", plan.unused === null ? "" : `-${plan.unused.toFixed(2)}%`],
  ];
  return (
    <>
      <div className="lh">{joined([plan.month_label ?? "", name ?? ""])}</div>
      <dl>
        {rows
          .filter(([, value]) => value)
          .map(([term, value]) => (
            <Fragment key={term}>
              <dt>{term}</dt>
              <dd>{value}</dd>
            </Fragment>
          ))}
        {net !== null && (
          <>
            <dt>Net</dt>
            <dd className={`net ${net >= 0 ? "pos" : "neg"}`}>
              <b>
                {net >= 0 ? "+" : "-"}
                {amount(Math.abs(net), currency)}
              </b>
            </dd>
          </>
        )}
      </dl>
    </>
  );
}

function Ledger({ g }: { g: StatsGroup }) {
  if (g.accounts.every((a) => !a.plan)) return null;
  return (
    <details className="ledger" id="ledgerBox">
      <summary>Month ledger</summary>
      <div id="ledger">
        {g.accounts.map((a, i) => a.plan && <LedgerMonth key={nameOf(a, i)} plan={a.plan} currency={g.currency} name={g.accounts.length > 1 ? nameOf(a, i) : null} />)}
      </div>
    </details>
  );
}

function Notes({ g }: { g: StatsGroup }) {
  if (g.shared) return <p className="note">From the shared pool, for the tab shown. The week starts on Monday; the day table shows the last 7 days, each day split by topic. % is a share of one account's weekly limit. Topic costs are the pool's own figures for each topic's sessions, warm-ups included; the warm-up share is an estimate. The model bars fill in once the pool has answered for each model.</p>;
  const several = g.accounts.length > 1;
  const prices = new Set(g.accounts.map((a) => a.plan?.price_eur ?? null));
  const scope = several ? "This week only, each account since its own last reset." : g.accounts.length ? "This week only (since the last reset)." : "No account limit is known.";
  return (
    <p className="note">
      {scope} % is a share of one account's weekly limit.
      {several && " The days and topics add the share each account gave to its own limit."}
      {prices.size > 1 && " These accounts have different plan prices, so their limits may differ in size: read the added percentages as rough, the money adds exactly."} Per-topic figures are estimates.
      {g.accounts.length > 0 && " The month ledger counts the billing month."}
    </p>
  );
}

function TokenHead({ first, share }: { first: string; share: string }) {
  return (
    <div className="srow shead">
      <span>{first}</span>
      <span />
      <span className="num">{share}</span>
      <span className="eur" title="Tokens sent for the first time or answered">
        New
      </span>
      <span className="eur wm" title="Tokens re-read from the provider's cache">
        Cached
      </span>
    </div>
  );
}

function Tokens({ g }: { g: StatsGroup }) {
  const reset = g.accounts[0]?.week_resets_ms ?? null;
  const dayMax = Math.max(1, ...g.days.map((d) => d.tokens ?? 0));
  const topicMax = Math.max(1, ...g.topics.map((t) => t.tokens ?? 0));
  const labels = topicModels(g.topics);
  const colors = modelColors(labels);
  return (
    <>
      <div id="weekCard">
        <div className="sum">
          <b>{count(g.tokens)}</b>
          <span>{joined([reset === null ? "new tokens in the last 7 days" : `new tokens since this week's limit started, ${resets(reset)}`, `${count(g.cache_read_tokens)} re-read from the cache`])}</span>
        </div>
      </div>
      <div id="dayTable">
        <TokenHead first="Last 7 days" share="" />
        {g.days.map((d) => {
          const slices = daySlices(d);
          return (
            <div className="dday" key={d.ts} data-ts={d.ts}>
              <TopicRow name={dayText(d.ts)} bar={<DayBar slices={slices} width={((d.tokens ?? 0) / dayMax) * 100} unit="" />} num="" eur={count(d.tokens)} warm={count(d.cache_read_tokens)} />
              {slices.length > 0 && (
                <div className="srow dtopics">
                  <span />
                  <p>
                    {slices.map((x) => (
                      <span key={x.name}>
                        {x.name} {count(x.tokens)}
                      </span>
                    ))}
                  </p>
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div className="sech">
        <h3>Topics</h3>
        {labels.length > 0 && (
          <div className="legend" id="modelLegend">
            {labels.map((l) => (
              <span key={l} style={{ "--c": colors[l] } as React.CSSProperties}>
                {modelName(l)}
              </span>
            ))}
          </div>
        )}
      </div>
      <p className="note" id="topicNote">
        {engineName(g.key)}, {reset === null ? "last 7 days" : "since the last reset"}
      </p>
      <div id="topicTable">
        <TokenHead first="Topic" share="Share" />
        {g.topics.map((t) => (
          <TopicRow key={t.name} name={t.name} bar={<ModelBar models={t.models ?? []} width={((t.tokens ?? 0) / topicMax) * 100} colors={colors} unit="" />} num={g.tokens ? pct(((t.tokens ?? 0) / g.tokens) * 100) : ""} eur={count(t.tokens)} warm={count(t.cache_read_tokens)} />
        ))}
        <div className="srow total">
          <span className="nm">Total</span>
          <span />
          <span className="num" />
          <span className="eur">{count(g.tokens)}</span>
          <span className="eur wm">{count(g.cache_read_tokens)}</span>
        </div>
      </div>
      <p className="note">
        Main conversations only, counted by Nier: not their sub-agents, nor what you run outside Nier. New tokens were sent for the first time or answered; cached ones were re-read from the provider's cache. Share is a topic's part of the new tokens. No price is shown, and no share of your limit per topic.
      </p>
    </>
  );
}

function Empty({ text }: { text: string }) {
  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>Stats</h2>
        </div>
        <p className="note">{text}</p>
      </div>
    </section>
  );
}

export function Stats() {
  const view = useStore((s) => s.stats);
  if (view) return <Board page={view.page} />;
  return <Empty text="No usage data yet." />;
}

export function Board({ page }: { page: StatsPage }) {
  const [key, setKey] = useState<string | null>(null);
  const tries = useRef(0);
  useEffect(() => {
    if (!page.pending || tries.current >= PENDING_TRIES) return;
    tries.current += 1;
    const t = setTimeout(refreshStats, 1500);
    return () => clearTimeout(t);
  }, [page]);
  const groups = byEngine(page.groups, (x) => x.key);
  const g = groups.find((x) => x.key === key) ?? groups[0];
  if (!g) return <Empty text="No usage data yet." />;
  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>Stats</h2>
          {groups.length > 1 && (
            <div className="seg" id="statsSeg" role="group" aria-label={page.group_label}>
              {groups.map((x) => (
                <button key={x.key} data-group={x.key} aria-pressed={x.key === g.key} onClick={() => setKey(x.key)}>
                  <EngineDot family={x.key} />
                  {engineName(x.key)}
                </button>
              ))}
            </div>
          )}
        </div>
        {g.tokens != null ? (
          <Tokens g={g} />
        ) : (
          <>
            <Week g={g} />
            <Days g={g} />
            <SharedCard g={g} />
            <PlanCard g={g} />
            <Topics g={g} />
            <Notes g={g} />
            <Ledger g={g} />
          </>
        )}
      </div>
    </section>
  );
}
