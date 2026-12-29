import type { PhoneRow, PhonesView } from "../api/types";
import { dayLabel } from "./events";

export function phoneDay(ts: number, now: number): string {
  const day = dayLabel(ts, now);
  return day === "Today" || day === "Yesterday" ? day.toLowerCase() : day;
}

function since(ts: number, now: number): string {
  const min = Math.floor((now - ts) / 60000);
  return min < 60 ? `${Math.max(min, 1)} min ago` : phoneDay(ts, now);
}

export function phoneLine(p: PhoneRow, now: number): string {
  if (p.refused_at == null) return `Used ${since(p.last_seen, now)}, added ${phoneDay(p.created, now)}`;
  const from = p.refused_from ?? "this computer, without the proxy";
  return `Refused ${since(p.refused_at, now)} from ${from}. Yours? Remove it, then add it again.`;
}

export function accessLine(view: PhonesView): string {
  const what = "Read, answer and write from your phone";
  if (!view.on) return `Off. ${what}.`;
  return view.phones.length ? what : `No phone yet. ${what}.`;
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
      ? "The computer does not answer. Check that Tailscale is on, then try again."
      : status === 403
        ? `The computer refused this phone: ${message}`
        : status === 404
          ? "Phone access is off at the computer."
          : `Not connected: ${message}`;
  return { expired: false, why };
}
