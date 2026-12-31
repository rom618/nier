import type { BootHealthOut, DiskView, HealthOut } from "../api/types";
import { type Key, t, tn } from "../lang";
import { bootLine } from "./boot";
import { grouped, monthDay, num } from "./format";
import { clock } from "./meta";

const UNITS = ["{n} KB", "{n} MB", "{n} GB", "{n} TB"] as const satisfies Key[];

export function bytesStr(n: number): string {
  if (n < 1024) return t("{n} B", { n });
  let v = n;
  let i = -1;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return t(UNITS[i], { n: v >= 100 || Number.isInteger(v) ? Math.round(v) : num(v, 1) });
}

const FULL_BELOW = 256 * 1024 ** 2;

export function diskLine(d: DiskView | null): string | null {
  if (!d) return null;
  if (d.full && d.free_bytes >= FULL_BELOW) return t("Disk full: space is back, resuming…");
  if (d.full) return t("Disk full: {free} free on {path} — agent replies can't be saved. Free space; Nier resumes by itself.", { free: bytesStr(d.free_bytes), path: d.path });
  if (d.low) return t("Disk almost full: {free} free on {path}", { free: bytesStr(d.free_bytes), path: d.path });
  return null;
}

export function diskTitle(d: DiskView): string {
  const free = t("{n} bytes free on {path}", { n: grouped(d.free_bytes), path: d.path });
  if (d.full) return t("{free}. Below the minimum Nier needs, so new messages are refused and agent replies cannot be saved.", { free });
  return t("{free}. Nier warns under 5 GB; below 256 MB it refuses messages.", { free });
}

export function serverLine(h: HealthOut | BootHealthOut): string {
  if ("step" in h) {
    const b = bootLine(h);
    return `${b.text}, ${b.detail}`;
  }
  if (h.ok) return tn(h.workers, "running, {n} agent live", "running, {n} agents live");
  if (h.disk_full) return t("not healthy, disk full ({free} free)", { free: bytesStr(h.disk_free) });
  if (!h.db) return t("not healthy, database not answering");
  return t("not healthy");
}

export function outageText(from: number, to: number): string {
  const at = (ms: number) => (monthDay(from) === monthDay(to) ? clock(ms) : `${monthDay(ms)} ${clock(ms)}`);
  return t("Disk was full from {from} to {to}: what the agent did meanwhile was not saved here; ask it to sum up.", { from: at(from), to: at(to) });
}
