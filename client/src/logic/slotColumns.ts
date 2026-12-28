export interface SlotColumns {
  columns: string;
  cut: string;
  spare: string;
}

export function slotColumns(needs: (number | null)[], numbers: number[], gap: number, extra: number): SlotColumns {
  const named = needs.filter((n) => n !== null).sort((a, b) => a - b);
  let taken = gap * (needs.length - 1) + needs.reduce<number>((sum, n, i) => sum + (n === null ? numbers[i] : 0), 0);
  const shares = named.map((n, k) => {
    const share = `calc((100% - ${taken}px) / ${named.length - k})`;
    taken += n;
    return share;
  });
  return {
    columns: needs.map((n, i) => (n === null ? `minmax(${numbers[i]}px, 1fr)` : `minmax(calc(min(${n}px, var(--cut)) + var(--spare)), 1fr)`)).join(" "),
    cut: shares.length ? `max(${shares.join(", ")})` : "0px",
    spare: shares.length ? `clamp(0px, calc((100% - ${taken}px) / ${named.length}), ${extra}px)` : "0px",
  };
}
