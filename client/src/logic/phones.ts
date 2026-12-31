import type { PhoneRow, PhonesView } from "../api/types";
import { t } from "../lang";
import { dayLabel, nearDay } from "./events";

export function phoneDay(ts: number, now: number): string {
  const day = dayLabel(ts, now);
  return nearDay(ts, now) ? day.toLowerCase() : day;
}

function since(ts: number, now: number): string {
  const min = Math.floor((now - ts) / 60000);
  return min < 60 ? t("{n} min ago", { n: Math.max(min, 1) }) : phoneDay(ts, now);
}

export function phoneLine(p: PhoneRow, now: number): string {
  if (p.refused_at == null) return t("Used {when}, added {day}", { when: since(p.last_seen, now), day: phoneDay(p.created, now) });
  const from = p.refused_from ?? t("this computer, without the proxy");
  return t("Refused {when} from {from}. Yours? Remove it, then add it again.", { when: since(p.refused_at, now), from });
}

export function accessLine(view: PhonesView): string {
  if (!view.on) return t("Off. Read, answer and write from your phone.");
  return view.phones.length ? t("Read, answer and write from your phone") : t("No phone yet. Read, answer and write from your phone.");
}

/** Minutes and seconds left of a code, null once it has expired. */
export function countdown(ms: number): string | null {
  const s = Math.ceil(ms / 1000);
  return s > 0 ? `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}` : null;
}

export function pairCodeOf(link: string): string | null {
  return /#pair=([^\s&#]+)/.exec(link)?.[1] ?? null;
}

export type Refusal = { expired: true } | { expired: false; why: string };

/** The sentence for each way the computer refuses a phone; no status when nothing answered. */
export function refusal(status: number | null, message: string): Refusal {
  if (status === 401) return { expired: true };
  const why =
    status === null
      ? t("The computer does not answer. Check that Tailscale is on, then try again.")
      : status === 403
        ? t("The computer refused this phone: {why}", { why: message })
        : status === 404
          ? t("Phone access is off at the computer.")
          : t("Not connected: {why}", { why: message });
  return { expired: false, why };
}
