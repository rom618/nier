import type { AccountUsage, EngineUsage, LimitWindow, OutAccount, PoolFamily, UsageView } from "../api/types";
import { type PlainKey, t, known, told } from "../lang";
import { dateTimeText } from "./format";
import { familyOf, poolWhy } from "./pool";

export function relative(ms: number): string {
  const mins = Math.floor(Math.max(0, ms) / 60_000);
  if (mins >= 1440) return t("{d}d {h}h", { d: Math.floor(mins / 1440), h: Math.floor((mins % 1440) / 60) });
  return mins >= 60 ? t("{h}h {m}m", { h: Math.floor(mins / 60), m: mins % 60 }) : t("{m}m", { m: mins });
}

export function when(ms: number, now: number): string {
  const sameDay = new Date(ms).toDateString() === new Date(now).toDateString();
  return dateTimeText(ms, { ...(!sameDay && { weekday: "short" }), hour: "2-digit", minute: "2-digit" });
}

export const poolFamilies = (usage: UsageView): PoolFamily[] => usage.engines.flatMap((e) => (e.pool ? [e.pool] : []));

/** The engines the header counts itself, the pool's having their own grid. */
export const ownEngines = (usage: UsageView): EngineUsage[] => usage.engines.filter((e) => !e.pool);

export const currentEngine = (usage: UsageView, engine: string | null, provider: string | null): EngineUsage | undefined => usage.engines.find((e) => e.key === familyOf(engine, provider));

/** An engine without a figure takes room only when the open conversation uses it, or when a usage service has no account left for it; the hover lists them all. */
export function shownEngines(list: EngineUsage[], current: string | undefined): EngineUsage[] {
  const shown = list.filter((e) => e.left_pct !== null || e.key === current || (e.none_available && e.from !== "sign_in"));
  return shown.length ? shown : list.slice(0, 1);
}

const STATE_WORDS: Record<AccountUsage["state"]["kind"], PlainKey> = {
  read: "not read yet",
  waiting: "not read yet",
  signed_out: "signed out",
  api_key: "API key",
  not_given: "no limits given",
  not_serving: "not serving",
  failed: "unknown",
};

/** Why a plain sign-in cannot serve: it is the engine's only account, so the engine is named instead of an account. */
const ownOut = (e: EngineUsage) => (e.from === "sign_in" ? e.out[0] : undefined);

export const nothingLeft = () => t("{n}% left", { n: 0 });

export function figure(e: EngineUsage): string {
  if (e.none_available) {
    const kind = ownOut(e)?.reason.kind;
    if (kind) return kind === "signed_out" ? t("signed out") : t("limit reached");
    const spent = e.out.flatMap((o) => (o.reason.kind === "limit" ? [o.reason.window] : []));
    if (!spent.length || spent.length < e.out.length) return t("no account");
    return spent.every((w) => w === "7d") ? nothingLeft() : t("limit reached");
  }
  if (e.left_pct !== null) return t("{n}% left", { n: Math.round(e.left_pct) });
  return t(e.accounts[0] ? STATE_WORDS[e.accounts[0].state.kind] : "not read yet");
}

export function tone(e: Pick<EngineUsage, "status" | "none_available">): "" | "amber" | "red" {
  if (e.none_available || e.status === "red") return "red";
  return e.status === "amber" ? "amber" : "";
}

export const offCount = (e: EngineUsage) => (e.none_available ? 0 : e.out.length);

const WINDOW_NAMES: Record<string, PlainKey> = { "5h": "5 h", "7d": "week" };
const windowName = (key: string) => (key in WINDOW_NAMES ? t(WINDOW_NAMES[key]) : key);

export const stands = (w: LimitWindow, now: number) => w.resets_at === null || w.resets_at > now;

/** With one account there is no choice to make; with several, only the one the service says served this conversation. */
export function servingAccount(e: EngineUsage | undefined, active: string | null): AccountUsage | undefined {
  if (!e || e.pool) return undefined;
  return e.accounts.length === 1 ? e.accounts[0] : e.accounts.find((a) => a.name !== null && a.name === active);
}

/** What is left of an engine's 5 hours: the account serving the conversation, else the account with the most left. None when no such window was read. */
export function fiveHoursLeft(e: EngineUsage, active: string | null, now: number): number | null {
  const leftOf = (a: AccountUsage) => a.windows.filter((w) => w.key === "5h" && stands(w, now)).map((w) => Math.max(0, Math.round(100 - w.used_pct)));
  const serving = servingAccount(e, active);
  const own = serving ? leftOf(serving) : [];
  const all = own.length ? own : e.accounts.filter((a) => !e.out.some((o) => o.name === a.name)).flatMap(leftOf);
  return all.length && !e.none_available ? Math.max(...all) : null;
}

export function outWords(o: OutAccount, now: number): string {
  if (o.reason.kind === "signed_out") return t("signed out: run `{how}`", { how: o.reason.how });
  if (o.reason.kind === "not_serving") return t("not serving: the usage service does not list it among its live accounts, check it there");
  const limit = o.reason.window === "5h" ? t("5-hour limit reached") : t("weekly limit reached");
  return o.until === null ? limit : t("{limit}, resets {when}", { limit, when: when(o.until, now) });
}

function outShort(o: OutAccount, now: number): string {
  if (o.reason.kind === "signed_out") return t("is signed out");
  if (o.reason.kind === "not_serving") return t("is not serving");
  return o.until === null ? t("is at its limit") : t("resets at {when}", { when: when(o.until, now) });
}

/** What the conversation says when its engine has no account to answer with; the message can still be sent. */
export function noAccountLine(e: EngineUsage | undefined, now: number): string | null {
  if (!e?.none_available) return null;
  const own = ownOut(e);
  if (own?.reason.kind === "signed_out") return t("{engine} is signed out: run `{how}`", { engine: e.label, how: own.reason.how });
  if (own?.reason.kind === "limit") return own.until === null ? t("{engine}'s limit is reached", { engine: e.label }) : t("{engine}'s limit is reached, it resets at {when}", { engine: e.label, when: when(own.until, now) });
  const who = e.out.map((o) => `${o.name ?? t("this sign-in")} ${outShort(o, now)}`).join(", ");
  const why = who || (e.pool ? poolWhy(e.pool.why ?? "") : told(e.why_said, known(e.why ?? "")));
  return why ? t("No {engine} account is available: {why}", { engine: e.label, why }) : t("No {engine} account is available", { engine: e.label });
}

const OLD_MS = 15 * 60_000;

/** What an account without an "out" reason has to say: why it has no figure, or how old its reading is. */
export function accountNotes(e: EngineUsage, a: AccountUsage, now: number): string[] {
  const out = e.out.find((o) => o.name === a.name);
  if (out) return [outWords(out, now)];
  if (a.state.kind === "failed") return [t("could not be read: {error}", { error: a.state.message.split("\n")[0] })];
  if (a.state.kind !== "read") return [e.accounts.length === 1 && e.why ? told(e.why_said, known(e.why)) : t(STATE_WORDS[a.state.kind])];
  if (a.windows.length === 0) return [e.why ? told(e.why_said, known(e.why)) : t("no limit was read")];
  if (e.from !== "sign_in") return [];
  const past = a.windows.filter((w) => !stands(w, now)).map((w) => t("{window} reset at {when}, not read since", { window: windowName(w.key), when: when(w.resets_at!, now) }));
  return a.read_at !== null && now - a.read_at > OLD_MS ? [...past, t("read at {when}", { when: when(a.read_at, now) })] : past;
}
