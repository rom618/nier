import { useEffect, useState, type CSSProperties } from "react";
import { slotColumns } from "../logic/slotColumns";

const COLUMNS = 10;
const GAP = 2;
const PAD = 8;
const SN_GAP = 6;
const MARK = 14;
const AGE = 56;

const font = (weight: number, rem: number) => `${weight} ${rem * parseFloat(getComputedStyle(document.documentElement).fontSize)}px "Source Sans 3"`;

export function useSlotColumns(names: (string | null)[]): CSSProperties {
  const [, setLoaded] = useState("");
  const text = names.join("");
  useEffect(() => {
    void document.fonts.load(font(700, 0.875), `${text}0123456789`).then(() => setLoaded(text));
  }, [text]);

  const ctx = document.createElement("canvas").getContext("2d")!;
  const width = (s: string, f: string) => {
    ctx.font = f;
    return Math.ceil(ctx.measureText(s).width);
  };
  const num = (i: number) => width(String(i + 1), font(700, 0.75));
  const need = (i: number) => {
    const name = names[i];
    if (name === null || name === undefined) return 0;
    return PAD + num(i) + SN_GAP + width(name, font(700, 0.875)) + 1 + MARK;
  };
  const cols = Array.from({ length: COLUMNS }, (_, i) => i);
  const { columns, cut, spare } = slotColumns(
    cols.map((i) => Math.max(need(i), need(i + COLUMNS)) || null),
    cols.map((i) => PAD * 2 + num(i)),
    GAP,
    AGE,
  );
  return { gridTemplateColumns: columns, "--cut": cut, "--spare": spare } as CSSProperties;
}
