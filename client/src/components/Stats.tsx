import { Fragment, type ReactNode, useEffect, useRef } from "react";
import type { StatsAccountUse, StatsDay, StatsGroup, StatsModel, StatsPage, StatsPlan } from "../api/types";
import { dateTimeText, num, percent as percentText, scaleVar, tok } from "../logic/format";
import { type DaySlice, PROVIDERS, byEngine, capText, daySlices, engineName, forecastText, modelColors, modelName, pct, poolLine, sizeOf, sumKnown, topicModels, poolWhy } from "../logic/pool";
import { refreshStats } from "../store/actions";
import { set, useStore } from "../store/store";
import { EngineDot } from "./UsageMeter";
import { type PlainKey, known, t, tn, told } from "../lang";

const SHADES = [100, 62, 80, 45];
const PENDING_TRIES = 20;

function resetText(ms: number): string {
  return dateTimeText(ms, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function dayText(ms: number): string {
  return dateTimeText(ms, { weekday: "short", day: "numeric", month: "short" });
}

const unitOf = (currency: string | null) => (currency === "€ excl. tax" ? "€" : (currency ?? ""));

const fixed = (x: number | null, digits: number) => (x === null ? "" : num(x, digits));

const percent = (x: number | null) => (x === null ? "" : pct(x));

const amount = (x: number | null, currency: string | null) => (x === null ? "" : `${num(x, 2)}${currency ? ` ${known(currency)}` : ""}`);

const joined = (parts: string[]) => parts.filter(Boolean).join(", ");

/** A plain sign-in's amounts, the symbol first; a usage service's keep their own form. */
const own = (x: number | null, currency: string | null) => (x === null ? "" : `${known(currency ?? "")}${num(x, 2)}`);

const UNKNOWN: PlainKey = "price not known";
const NO_LIMIT: PlainKey = "An API key has no limit, so there is no %.";
const OWN_COST: PlainKey = "Claude Code's own cost figure, at list price. Your bill can differ.";
const FROM_PLAN: PlainKey = "Your plan price x the % used.";
const NEVER_WARM: PlainKey = "What keeping idle conversations warm cost. Nier does not do it with a plain sign-in, so it is 0.";

const nameOf = (a: StatsAccountUse, i: number) => a.label ?? t("Account {n}", { n: i + 1 });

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

function ModelBar({ models, width, colors, unit, about }: { models: StatsModel[]; width: number; colors: Record<string, string>; unit: string; about?: boolean }) {
  const size = (m: StatsModel) => m.eur ?? m.pct ?? m.tokens ?? 0;
  const total = models.reduce((s, m) => s + size(m), 0);
  const label = models.map((m) => (about ? t("{model} about {n}%", { model: modelName(m.model), n: Math.round((size(m) / total) * 100) }) : joined([`${modelName(m.model)}${m.pct === null ? "" : ` ${pct(m.pct)}`}${counted(m.tokens)}`, amount(m.eur, unit)]))).join("; ");
  return (
    <div className="split" style={{ width: `${width}%` }} role="img" aria-label={label} title={label}>
      {models.map((m) => (
        <i key={m.model} style={{ width: `${total > 0 ? (size(m) / total) * 100 : 0}%`, background: colors[m.model] }} />
      ))}
    </div>
  );
}

function DayBar({ slices, width, unit, about }: { slices: DaySlice[]; width: number; unit: string; about?: boolean }) {
  const total = slices.reduce((s, x) => s + sizeOf(x), 0);
  return (
    <div className="split" style={{ width: `${width}%` }}>
      {slices.map((x, i) => (
        <i
          key={x.name}
          title={about ? t("about {name} {figure}", { name: x.name, figure: x.pct === null ? own(x.eur, unit) : pct(x.pct) }) : joined([`${x.name}${x.pct === null ? "" : ` ${pct(x.pct)}`}${counted(x.tokens)}`, amount(x.eur, unit)])}
          style={{ width: `${total > 0 ? (sizeOf(x) / total) * 100 : 0}%`, background: x.outside ? "color-mix(in srgb,var(--text-muted) 40%,var(--track))" : `color-mix(in srgb,var(--accent) ${SHADES[i % SHADES.length]}%,var(--track))` }}
        />
      ))}
    </div>
  );
}

const resets = (ms: number | null) => (ms === null ? "" : t("resets {when}", { when: resetText(ms) }));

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
  const money = (x: number | null) => (g.about ? own(x, g.currency) : amount(x, g.currency));
  if (g.about === "money")
    return (
      <div id="weekCard">
        <div className="sum">
          <b>{money(g.week_eur)}</b>
          <span>{t("about, in the last 7 days")}{g.today_eur === null ? "" : `. ${t("Today {figure}", { figure: money(g.today_eur) })}`}</span>
        </div>
      </div>
    );
  if (g.accounts.length > 1) return <AccountRows id="weekCard" head={t("This week's limits")} currency={g.currency} rows={g.accounts.map((a, i) => ({ name: nameOf(a, i), when: resets(a.week_resets_ms), num: fixed(a.week_pct, 1), eur: fixed(a.week_eur, 2) }))} />;
  const one = g.accounts[0];
  const share = one ? one.week_pct : g.week_pct;
  if (share === null) return null;
  const last7 = sumKnown(g.days, (d) => d.pct);
  const phrase = one ? joined([t("of this week's limit used"), resets(one.week_resets_ms), money(one.week_eur)]) : joined([t("of an account used since Monday"), amount(g.week_eur, g.currency)]);
  const rest = one ? "" : `${g.days.length > 0 && last7 !== null ? `. ${t("Last 7 days {figure}", { figure: pct(last7) })}` : ""}${g.today_pct === null ? "" : `. ${t("Today {figure}", { figure: joined([pct(g.today_pct), amount(g.today_eur, g.currency)]) })}`}`;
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

/** A service's day without a figure among known ones is 0; a plain sign-in's stays blank. */
function shownDays(days: StatsDay[], estimated: boolean) {
  const known = (of: "pct" | "eur") => days.some((d) => d[of] !== null || d.topics.some((t) => t[of] !== null));
  const shown = (d: StatsDay, of: "pct" | "eur", any: boolean) => (estimated ? d[of] : (d[of] ?? (d.topics.length ? sumKnown(d.topics, (t) => t[of]) : any ? 0 : null)));
  const [anyPct, anyEur] = [known("pct"), known("eur")];
  return days.map((d) => ({ ...d, shownPct: shown(d, "pct", anyPct), shownEur: shown(d, "eur", anyEur) }));
}

function Days({ g }: { g: StatsGroup }) {
  if (!g.days.length) return null;
  const money = g.about === "money";
  const whole = g.days.every((d) => d.pct !== null);
  const days = shownDays(g.days, !!g.about);
  const byPct = days.some((d) => d.shownPct !== null);
  const sized = (d: (typeof days)[number]) => (byPct ? d.shownPct : d.shownEur);
  const max = Math.max(byPct ? 1 : 0.01, ...days.map((d) => sized(d) ?? 0));
  const meter = t("{name}'s own meter, one account's week = 100%. It can be off by 1 a day.", { name: PROVIDERS[g.key]?.name });
  return (
    <div id="dayTable">
      <div className="srow shead">
        <span>{g.about === "topics" ? t("Last 7 days (per topic: about)") : whole ? t("Last 7 days") : t("Last 7 days, Nier only")}</span>
        <span />
        <span className="num" title={money ? t(NO_LIMIT) : g.about ? meter : undefined}>
          %
        </span>
        <span className="eur" title={money ? t(OWN_COST) : g.about ? t(FROM_PLAN) : undefined}>
          {money ? t("about {unit}", { unit: unitOf(g.currency) }) : unitOf(g.currency)}
        </span>
        <span className="eur wm" />
      </div>
      {days.map((d) => {
        const slices = daySlices(d, !!g.about);
        const value = sized(d);
        const width = ((value ?? 0) / max) * 100;
        const unshared = g.about === "topics" && d.topics.some((t) => t.pct === null);
        const bar = value === null ? null : slices.length && !unshared ? <DayBar slices={slices} width={width} unit={unitOf(g.currency)} about={!!g.about} /> : <Plain width={width} color={unshared ? "var(--accent)" : scaleVar(value)} />;
        return (
          <div className="dday" key={d.ts} data-ts={d.ts}>
            <TopicRow name={dayText(d.ts)} bar={bar} num={money ? "–" : fixed(d.shownPct, 1)} eur={fixed(d.shownEur, 2)} warm="" />
            {slices.length > 0 && (
              <div className="srow dtopics">
                <span />
                <p>
                  {slices.map((x) => (
                    <span key={x.name} className={x.outside ? "dout" : undefined} title={(g.about ? x.eur !== null && t("about {name} {figure}", { name: x.name, figure: own(x.eur, g.currency) }) : amount(x.eur, g.currency)) || undefined}>
                      {x.name} {money ? own(x.eur, g.currency) : g.about && x.pct === null ? t(UNKNOWN) : percent(x.pct)}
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
        {poolLine(s)}. {s.why ? `${poolWhy(s.why)[0].toUpperCase()}${poolWhy(s.why).slice(1)}. ` : ""}
        {forecastText(s)}
        {s.caps.length ? ` ${t("Your caps: {list}.", { list: s.caps.map(capText).join(", ") })}` : ` ${t("No cap on you.")}`}
      </span>
    </div>
  );
}

const monthShare = (plan: StatsPlan | null) => (plan && plan.month_used !== null && plan.capacity ? (plan.month_used / plan.capacity) * 100 : null);

const renews = (plan: StatsPlan | null) => (plan?.month_end_ms ? t("renews {when}", { when: dayText(plan.month_end_ms) }) : "");

function PlanCard({ g }: { g: StatsGroup }) {
  if (g.accounts.every((a) => monthShare(a.plan) === null)) return null;
  if (g.accounts.length > 1) return <AccountRows id="monthCard" head={t("This billing month's plan used")} currency={null} rows={g.accounts.map((a, i) => ({ name: nameOf(a, i), when: renews(a.plan), num: fixed(monthShare(a.plan), 1), eur: "" }))} />;
  const plan = g.accounts[0].plan!;
  return (
    <div id="monthCard" className="sum month">
      <b>{percent(monthShare(plan))}</b>
      <span>
        {joined([t("of this billing month's plan used ({used} of {capacity} of a week)", { used: percent(plan.month_used), capacity: percent(plan.capacity) }), renews(plan)])}
        {!!plan.bonus && `. ${t("Early weekly resets added {bonus} free, so it can pass 100%", { bonus: pct(plan.bonus) })}`}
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
  const money = g.about === "money";
  const warm = g.about ? g.warm_eur : (g.warm_eur ?? (g.topics.length || g.shared ? sumKnown(g.topics, (t) => t.warm_eur) : null));
  // A plain sign-in with money to show and no warm-up figure: a model without a listed price warmed.
  const warmText = (x: number | null) => (g.about && g.currency && x === null ? t(UNKNOWN) : fixed(x, 2));
  const conversations = g.topics.length || g.shared ? sumKnown(g.topics, (t) => t.conversations) : null;
  return (
    <>
      <div className="sech">
        <h3>{t("Topics")}</h3>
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
        {engineName(g.key)}, {g.shared ? t("since Monday") : g.accounts.length ? t("since the last reset") : t("last 7 days")}
        {conversations !== null && `, ${tn(conversations, "{n} conversations##total", "{n} conversations##total")}`}
      </p>
      <div id="topicTable">
        <div className="srow shead">
          <span>{t("Topic")}</span>
          <span />
          <span className="num" title={money ? t(NO_LIMIT) : g.about ? t("{name}'s own % split by what each topic sent, at list-price weights, sub-agents included.", { name: PROVIDERS[g.key].name }) : undefined}>
            {g.about === "topics" ? t("about %") : "%"}
          </span>
          <span className="eur" title={money ? t(OWN_COST) : g.about ? t(FROM_PLAN) : undefined}>
            {g.about ? t("about {unit}", { unit }) : unit}
          </span>
          <span className="eur wm" title={g.warms === false ? t(NEVER_WARM) : undefined}>
            {t("warm-up {unit}", { unit })}
          </span>
        </div>
        {g.topics.map((topic) => {
          const value = sized(topic);
          const width = ((value ?? 0) / max) * 100;
          const unshared = g.about === "topics" && topic.pct === null;
          const models = topic.models && !(g.about && topic.models.some((m) => (money ? m.eur : m.pct) === null)) ? topic.models : null;
          const bar = unshared ? <span className="when">{t(UNKNOWN)}</span> : value === null ? null : models ? <ModelBar models={models} width={width} colors={colors} unit={unit} about={!!g.about} /> : <Plain width={width} color="var(--accent)" />;
          return <TopicRow key={topic.name} name={topic.name} bar={bar} num={money ? "–" : fixed(topic.pct, 1)} eur={fixed(topic.eur, 2)} warm={unshared ? "" : warmText(topic.warm_eur)} />;
        })}
        {g.outside.map((o) => (
          <div className="srow outside" key={o.label} data-outside={o.label}>
            <span className="nm" title={o.hint && told(o.hint_said, known(o.hint))}>
              {known(o.label)}
            </span>
            <span className="when">{g.about && o.pct === null ? t(UNKNOWN) : ""}</span>
            <span className="num">{fixed(o.pct, 1)}</span>
            <span className="eur">{fixed(o.eur, 2)}</span>
            <span className="wm" />
          </div>
        ))}
        {(g.total_pct !== null || g.total_eur !== null) && (
          <div className="srow total">
            <span className="nm">{t("Total")}</span>
            <span />
            <span className="num">{money ? "–" : fixed(g.total_pct, 1)}</span>
            <span className="eur">{fixed(g.total_eur, 2)}</span>
            <span className="eur wm">{warmText(warm)}</span>
          </div>
        )}
        {g.warm_pct !== null && (
          <p className="note" id="warmNote">
            {t("Warming cost {cost}. Cold rebuilds it avoided would have cost about {avoided}.", { cost: joined([pct(g.warm_pct), amount(g.warm_eur, g.currency)]), avoided: joined([pct(g.warm_pct * 2.4), amount(g.warm_eur === null ? null : g.warm_eur * 2.4, g.currency)]) })}
          </p>
        )}
      </div>
    </>
  );
}

function LedgerMonth({ plan, currency, name }: { plan: StatsPlan; currency: string | null; name: string | null }) {
  const net = plan.net_eur;
  const rows: [PlainKey, string][] = [
    ["Price", amount(plan.price_eur, currency)],
    ["Capacity", plan.capacity === null ? "" : percentText(num(plan.capacity, 2))],
    ["Rate", plan.rate === null ? "" : t("{n} {currency} per %", { n: num(plan.rate, 4), currency: known(currency ?? "") })],
    ["Used", joined([plan.used === null ? "" : percentText(num(plan.used, 2)), amount(plan.used_eur, currency)])],
    ["Used so far", percent(plan.month_used)],
    ["Bonus from free resets", plan.bonus === null ? "" : `+${percentText(num(plan.bonus, 2))}`],
    ["Unused at reset", plan.unused === null ? "" : `-${percentText(num(plan.unused, 2))}`],
  ];
  return (
    <>
      <div className="lh">{joined([plan.month_label ?? "", name ?? ""])}</div>
      <dl>
        {rows
          .filter(([, value]) => value)
          .map(([term, value]) => (
            <Fragment key={term}>
              <dt>{t(term)}</dt>
              <dd>{value}</dd>
            </Fragment>
          ))}
        {net !== null && (
          <>
            <dt>{t("Net")}</dt>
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
      <summary>{t("Month ledger")}</summary>
      <div id="ledger">
        {g.accounts.map((a, i) => a.plan && <LedgerMonth key={nameOf(a, i)} plan={a.plan} currency={g.currency} name={g.accounts.length > 1 ? nameOf(a, i) : null} />)}
      </div>
    </details>
  );
}

function Notes({ g }: { g: StatsGroup }) {
  const cold = g.warms === false ? t("Nothing is kept warm with this sign-in.") : "";
  if (g.about === "money") return <p className="note">{cold}</p>;
  if (g.about) {
    const { name, site } = PROVIDERS[g.key];
    return (
      <p className="note" title={t("{name} gives one figure for the whole account. What ran on this computer is known; the rest cannot be told apart, so it is spread over the topics.", { name })}>
        {t("Use on {site}, your phone or another computer is spread over the topics.", { site })} {cold}
      </p>
    );
  }
  if (g.shared) return <p className="note">{t("From the shared pool, for the tab shown. The week starts on Monday; the day table shows the last 7 days, each day split by topic. % is a share of one account's weekly limit. Topic costs are the pool's own figures for each topic's sessions, warm-ups included; the warm-up share is an estimate. The model bars fill in once the pool has answered for each model.")}</p>;
  const several = g.accounts.length > 1;
  const prices = new Set(g.accounts.map((a) => a.plan?.price_eur ?? null));
  const scope = several ? t("This week only, each account since its own last reset.") : g.accounts.length ? t("This week only (since the last reset).") : t("No account limit is known.");
  return (
    <p className="note">
      {scope} {t("% is a share of one account's weekly limit.")}
      {several && ` ${t("The days and topics add the share each account gave to its own limit.")}`}
      {prices.size > 1 && ` ${t("These accounts have different plan prices, so their limits may differ in size: read the added percentages as rough, the money adds exactly.")}`} {t("Per-topic figures are estimates.")}
      {g.accounts.length > 0 && ` ${t("The month ledger counts the billing month.")}`}
    </p>
  );
}

function TokenHead({ first, share }: { first: string; share: string }) {
  return (
    <div className="srow shead">
      <span>{first}</span>
      <span />
      <span className="num">{share}</span>
      <span className="eur" title={t("Tokens sent for the first time or answered")}>
        {t("New##tokens")}
      </span>
      <span className="eur wm" title={t("Tokens re-read from the provider's cache")}>
        {t("Cached")}
      </span>
    </div>
  );
}

function Tokens({ g }: { g: StatsGroup }) {
  const reset = g.accounts[0]?.week_resets_ms ?? null;
  const dayMax = Math.max(1, ...g.days.map((d) => d.tokens ?? 0));
  const topicMax = Math.max(1, ...g.topics.map((x) => x.tokens ?? 0));
  const labels = topicModels(g.topics);
  const colors = modelColors(labels);
  return (
    <>
      <div id="weekCard">
        <div className="sum">
          <b>{count(g.tokens)}</b>
          <span>{joined([reset === null ? t("new tokens in the last 7 days") : t("new tokens since this week's limit started, {resets}", { resets: resets(reset) }), t("{n} re-read from the cache", { n: count(g.cache_read_tokens) })])}</span>
        </div>
      </div>
      <div id="dayTable">
        <TokenHead first={t("Last 7 days")} share="" />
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
        <h3>{t("Topics")}</h3>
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
        {engineName(g.key)}, {reset === null ? t("last 7 days") : t("since the last reset")}
      </p>
      <div id="topicTable">
        <TokenHead first={t("Topic")} share={t("Share")} />
        {g.topics.map((t) => (
          <TopicRow key={t.name} name={t.name} bar={<ModelBar models={t.models ?? []} width={((t.tokens ?? 0) / topicMax) * 100} colors={colors} unit="" />} num={g.tokens ? pct(((t.tokens ?? 0) / g.tokens) * 100) : ""} eur={count(t.tokens)} warm={count(t.cache_read_tokens)} />
        ))}
        <div className="srow total">
          <span className="nm">{t("Total")}</span>
          <span />
          <span className="num" />
          <span className="eur">{count(g.tokens)}</span>
          <span className="eur wm">{count(g.cache_read_tokens)}</span>
        </div>
      </div>
      <p className="note">{g.key in PROVIDERS ? t("Sub-agents included. Not what you run outside Nier.") : t("Main conversations only, counted by Nier: not their sub-agents, nor what you run outside Nier.")}</p>
    </>
  );
}

function Empty({ text }: { text: string }) {
  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>{t("Stats")}</h2>
        </div>
        <p className="note">{text}</p>
      </div>
    </section>
  );
}

export function Stats() {
  const view = useStore((s) => s.stats);
  if (view) return <Board page={view.page} />;
  return <Empty text={t("No usage data yet.")} />;
}

export function Board({ page }: { page: StatsPage }) {
  const key = useStore((s) => s.statsKey);
  const tries = useRef(0);
  useEffect(() => {
    if (!page.pending || tries.current >= PENDING_TRIES) return;
    tries.current += 1;
    const t = setTimeout(refreshStats, 1500);
    return () => clearTimeout(t);
  }, [page]);
  const groups = byEngine(page.groups, (x) => x.key);
  const g = groups.find((x) => x.key === key) ?? groups[0];
  if (!g) return <Empty text={t("No usage data yet.")} />;
  return (
    <section className="view page" id="v-stats">
      <div className={g.about ? "pin about" : "pin"}>
        <div className="phead">
          <h2>{t("Stats")}</h2>
          {groups.length > 1 && (
            <div className="seg" id="statsSeg" role="group" aria-label={known(page.group_label)}>
              {groups.map((x) => (
                <button key={x.key} data-group={x.key} aria-pressed={x.key === g.key} onClick={() => set({ statsKey: x.key })}>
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
