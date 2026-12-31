import { language, locale, t } from "../lang";

const two = (n: number) => String(n).padStart(2, "0");

/** `toFixed`, with the decimal mark of the window's language. */
export const num = (x: number, digits: number) => x.toFixed(digits).replace(".", (1.1).toLocaleString(language()).charAt(1));
export const grouped = (n: number) => n.toLocaleString(language() === "en" ? "en-US" : language());
/** The server's `short_of`. */
export function shortOf(text: string): string {
  const first = [...text.split("\n")[0].trim()];
  return first.length > 80 ? `${first.slice(0, 80).join("")}...` : first.join("");
}

export const percent = (n: number | string) => t("{n}%", { n });

export const dateText = (ms: number, how: Intl.DateTimeFormatOptions) => new Date(ms).toLocaleDateString(locale(), how);
export const timeText = (ms: number, how: Intl.DateTimeFormatOptions) => new Date(ms).toLocaleTimeString(locale(), how);
export const dateTimeText = (ms: number, how?: Intl.DateTimeFormatOptions) => new Date(ms).toLocaleString(locale(), how);
export const monthDay = (ms: number) => dateText(ms, { month: "short", day: "numeric" });
export const hourMinute = (ms: number) => timeText(ms, { hour: "2-digit", minute: "2-digit" });

export function dur(seconds: number, underAnHour: (s: number) => string): string {
  const s = Math.floor(Math.max(0, seconds));
  if (s < 3600) return underAnHour(s);
  const m = Math.floor(s / 60);
  const h = Math.floor(m / 60);
  const d = Math.floor(h / 24);
  return d ? t("{d}d {h}h {m}m", { d, h: h % 24, m: two(m % 60) }) : t("{h}h {m}m", { h, m: two(m % 60) });
}

export function fmt(s: number): string {
  return dur(s, (r) => t("{m}m {s}s", { m: Math.floor(r / 60), s: two(r % 60) }));
}

export function fmtS(s: number): string {
  return dur(s, (r) => (r < 60 ? t("{s}s", { s: r }) : t("{m}m {s}s", { m: Math.floor(r / 60), s: r % 60 })));
}

export function minutesLeft(minutes: number): string {
  return t("{time} left", { time: dur(minutes * 60, () => t("{n} min", { n: minutes })) });
}

export function tok(n: number): string {
  if (n < 1000) return String(Math.round(n));
  const k = Math.round(n / 100) / 10;
  if (k < 1000) return `${num(k, 1)}k`;
  const m = Math.round(n / 100000) / 10;
  return m < 1000 ? `${num(m, 1)}M` : `${num(Math.round(n / 100000000) / 10, 1)}G`;
}

export function agentTokensTitle(a: { tokens: number; input_tokens: number; output_tokens: number; cache_read_tokens: number; cache_write_tokens: number }): string {
  return [
    t("Context at last request: {n}", { n: tok(a.tokens) }),
    t("Output total: {n}", { n: tok(a.output_tokens) }),
    t("Cache read total: {n}", { n: tok(a.cache_read_tokens) }),
    t("Cache write total: {n}", { n: tok(a.cache_write_tokens) }),
    t("New input total: {n}", { n: tok(a.input_tokens) }),
  ].join("\n");
}

export function ageStr(minutes: number): string {
  return dur(minutes * 60, (s) => t("{m}m", { m: Math.floor(s / 60) }));
}

/** The top bar keeps "15m" in every language: "15 min" does not fit its slots. */
export function barAge(minutes: number): string {
  return dur(minutes * 60, (s) => t("{m}m##bar", { m: Math.floor(s / 60) }));
}

export function minutesSince(created: number, now: number): number {
  return Math.max(0, Math.floor((now - created) / 60000));
}

export type Scale = "good" | "mid" | "bad";

export function scale(p: number): Scale {
  return p >= 90 ? "bad" : p >= 60 ? "mid" : "good";
}

export function scaleVar(p: number): string {
  return p >= 90 ? "var(--danger)" : p >= 60 ? "var(--warn)" : "var(--ok)";
}
