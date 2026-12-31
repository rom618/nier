import { t } from "../lang";

export interface Me {
  read_only: boolean;
  mirror: boolean;
  as_of: number | null;
  host_label: string | null;
  phone: boolean;
}

export const NOT_READ_ONLY: Me = { read_only: false, mirror: false, as_of: null, host_label: null, phone: false };

const READS_ONLY = /^\/api\/topics\/\d+\/folder\/preview$/;

export const blocksWrite = (readOnly: boolean, method: string, path = ""): boolean => readOnly && !["GET", "HEAD"].includes(method.toUpperCase()) && !READS_ONLY.test(path);

export function mirrorLine(asOf: number | null, host: string | null): string {
  const offline = t("{host} is offline", { host: host ?? t("the main computer") });
  if (asOf === null) return t("Copy of an earlier state, {offline}", { offline });
  const at = new Date(asOf);
  const hh = String(at.getHours()).padStart(2, "0");
  const mm = String(at.getMinutes()).padStart(2, "0");
  return t("Copy from {time}, {offline}", { time: `${hh}:${mm}`, offline });
}

export function meChanged(before: Me, after: Me): boolean {
  return before.mirror !== after.mirror || before.as_of !== after.as_of;
}
