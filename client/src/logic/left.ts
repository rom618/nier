import type { PoolFamily, UsageAccount, UsageView } from "../api/types";

export function relative(ms: number): string {
  const mins = Math.floor(Math.max(0, ms) / 60_000);
  if (mins >= 1440) return `${Math.floor(mins / 1440)}d ${Math.floor((mins % 1440) / 60)}h`;
  return mins >= 60 ? `${Math.floor(mins / 60)}h ${mins % 60}m` : `${mins}m`;
}

export const poolFamilies = (usage: UsageView): PoolFamily[] => usage.engines.flatMap((e) => (e.pool ? [e.pool] : []));

const OLD_MS = 15 * 60_000;

const clock = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });

/** A plain sign-in is read now and then: its window past the reset has no figure, and an old or missing one says so. */
export function accountRows(usage: UsageView, now: number): UsageAccount[] {
  return usage.engines.flatMap((e) =>
    e.accounts.map((a) => {
      const own = e.from === "sign_in";
      const past = own ? a.windows.filter((w) => w.resets_at !== null && w.resets_at <= now) : [];
      const rows = a.windows.filter((w) => !past.includes(w)).map((w) => ({ l: w.key, p: w.used_pct, r: w.resets_at === null ? "" : relative(w.resets_at - now) }));
      const notes = [
        ...past.map((w) => `${w.key} reset at ${clock(w.resets_at!)}, not read since`),
        ...(own && a.windows.length === 0 && e.why ? [e.why] : []),
        ...(own && a.read_at !== null && now - a.read_at > OLD_MS ? [`read at ${clock(a.read_at)}`] : []),
        ...(!own && a.state.kind === "failed" && e.why ? [e.why] : []),
      ];
      return { name: a.name ?? e.label, rows, ...(notes.length > 0 && { notes }) };
    }),
  );
}
