import type { BootHealthOut } from "../api/types";
import { t } from "../lang";

const MB = 1024 ** 2;

export function bootLine(b: BootHealthOut): { text: string; detail: string; why: string } {
  const why = t("Nier copied the database and is applying the new version; this can take several minutes when the disk is busy.");
  switch (b.step) {
    case "backup":
      return { text: t("Updating the database"), detail: t("copying {done} / {total} MB", { done: Math.floor((b.done ?? 0) / MB), total: Math.floor((b.total ?? 0) / MB) }), why };
    case "migrate":
      return { text: t("Updating the database"), detail: t("applying {list}", { list: (b.pending ?? []).join(", ") }), why };
    case "open":
      return { text: t("Nier is starting"), detail: t("opening the database"), why };
    case "startup":
      return { text: t("Nier is starting"), detail: t("startup tasks"), why };
  }
}
