export const QUIET_MS = 150;

const nudge = (at: number) => (at > 0 ? at - 1 : at + 1);

function snap(el: Element) {
  const css = getComputedStyle(el);
  if (el.scrollHeight > el.clientHeight && /auto|scroll/.test(css.overflowY)) {
    const top = el.scrollTop;
    el.scrollTop = nudge(top);
    el.scrollTop = top;
  }
  if (el.scrollWidth > el.clientWidth && /auto|scroll/.test(css.overflowX)) {
    const left = el.scrollLeft;
    el.scrollLeft = nudge(left);
    el.scrollLeft = left;
  }
}

/** WebKitGTK can rest a wheel scroll on a fraction of a pixel, which blurs the text, and a move under 1px fires no scroll event; a 1px round trip once at rest lands on a whole pixel. */
export function snapAfterWheel(root: EventTarget): () => void {
  const wheeled = new Set<Element>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let frame = 0;
  const hold = () => {
    clearTimeout(timer);
    cancelAnimationFrame(frame);
  };
  const run = () => {
    wheeled.forEach(snap);
    wheeled.clear();
  };
  // A snap during a scroll cancels the rest of it: the frames let a late scroll event arrive and restart the wait.
  const settle = () => {
    hold();
    timer = setTimeout(() => {
      frame = requestAnimationFrame(() => {
        frame = requestAnimationFrame(run);
      });
    }, QUIET_MS);
  };
  const wheel = (e: Event) => {
    for (let el = e.target as Element | null; el; el = el.parentElement) wheeled.add(el);
    settle();
  };
  const scroll = (e: Event) => {
    if (wheeled.has(e.target as Element)) settle();
  };
  const opts = { capture: true, passive: true };
  root.addEventListener("wheel", wheel, opts);
  root.addEventListener("scroll", scroll, opts);
  return () => {
    hold();
    root.removeEventListener("wheel", wheel, opts);
    root.removeEventListener("scroll", scroll, opts);
  };
}
