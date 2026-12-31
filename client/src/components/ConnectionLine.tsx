import type { BootHealthOut } from "../api/types";
import { bootLine } from "../logic/boot";
import { t } from "../lang";

export function ConnectionLine({ boot }: { boot: BootHealthOut | null }) {
  if (!boot) {
    return (
      <div className="sysline" role="status" id="offline">
        {t("Connection lost, retrying")}
      </div>
    );
  }
  const line = bootLine(boot);
  return (
    <div className="sysline" role="status" id="booting" title={line.why}>
      {line.text} — {line.detail}
    </div>
  );
}
