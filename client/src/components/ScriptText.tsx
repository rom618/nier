import type { Item } from "../api/types";
import { t } from "../lang";

export function ScriptText({ item }: { item: Item }) {
  if (item.body?.trim()) return <pre className="cmd">{item.body}</pre>;
  return <div className="fst">{item.cmd ? t("The script text is not available here; the file is {file}.", { file: item.cmd }) : t("The script text is not available here.")}</div>;
}
