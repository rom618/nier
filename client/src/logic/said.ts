import type { ClosedItem, Item } from "../api/types";
import { known, told } from "../lang";
import { shortOf } from "./format";

/** An item Nier wrote with values, in the window's language; `en` keeps the English for a change of language. */
export function toldItem(item: Item): Item {
  if (!item.said) return item;
  const en = item.en ?? { text: item.text, short: item.short, line: item.closed?.line };
  const text = told(item.said.text, en.text);
  const closed = item.closed && en.line !== undefined ? { ...item.closed, line: told(item.said.closed_line, known(en.line)) } : item.closed;
  return { ...item, en, text, short: item.said.text ? shortOf(text) : en.short, closed };
}

export function toldClosed(row: ClosedItem): ClosedItem {
  if (!row.said) return row;
  const text = told(row.said.text, row.text);
  return { ...row, text, short: row.said.text ? shortOf(text) : row.short, line: told(row.said.closed_line, known(row.line)) };
}
