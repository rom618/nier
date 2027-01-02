import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { setFind } from "../store/actions";
import { useStore } from "../store/store";
import { t } from "../lang";

interface HighlightApi {
  highlights?: Map<string, unknown>;
}

function highlightRegistry(): Map<string, unknown> | null {
  const css = (globalThis as { CSS?: HighlightApi }).CSS;
  return css?.highlights ?? null;
}

/** The most matches coloured at once, around the current one: each costs time at every redraw. */
const PAINTED = 400;
const TYPING_MS = 120;
const RESCAN_MS = 1000;

interface Match {
  node: Node;
  at: number;
}

interface Found {
  query: string;
  matches: Match[];
}

function findMatches(root: Element | null, query: string): Match[] {
  const q = query.toLowerCase();
  if (!root || !q) return [];
  const out: Match[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const text = (n.nodeValue ?? "").toLowerCase();
    for (let i = text.indexOf(q); i >= 0; i = text.indexOf(q, i + q.length)) out.push({ node: n, at: i });
  }
  return out;
}

// Static: the browser updates every live Range at each change of the page.
function rangeOf({ node, at }: Match, length: number): StaticRange {
  return new StaticRange({ startContainer: node, startOffset: at, endContainer: node, endOffset: at + length });
}

function paint({ query, matches }: Found, cur: number) {
  const reg = highlightRegistry();
  document.querySelectorAll(".find-cur").forEach((el) => el.classList.remove("find-cur"));
  if (reg && typeof Highlight !== "undefined") {
    const from = Math.max(0, cur - PAINTED / 2);
    const near = matches.slice(from, from + PAINTED).filter((_, i) => from + i !== cur);
    reg.set("find", new Highlight(...near.map((m) => rangeOf(m, query.length))));
    reg.set("find-cur", new Highlight(...matches.slice(cur, cur + 1).map((m) => rangeOf(m, query.length))));
  } else matches[cur]?.node.parentElement?.closest(".msg")?.classList.add("find-cur");
}

function unpaint() {
  const reg = highlightRegistry();
  reg?.delete("find");
  reg?.delete("find-cur");
  document.querySelectorAll(".find-cur").forEach((el) => el.classList.remove("find-cur"));
}

export function FindBar() {
  const open = useStore((s) => s.find);
  return open ? <FindBarOpen /> : null;
}

function FindBarOpen() {
  const [query, setQuery] = useState("");
  const [cur, setCur] = useState(0);
  const [found, setFound] = useState<Found>({ query: "", matches: [] });
  const count = found.matches.length;
  const at = count ? Math.min(cur, count - 1) : 0;
  const input = useRef<HTMLInputElement>(null);
  const size = useStore((s) => (s.current === null ? 0 : (s.events[s.current]?.length ?? 0)));
  const current = useStore((s) => s.current);
  const shown = useRef("");
  const rescan = useRef(0);
  const scan = () => setFound({ query, matches: findMatches(document.getElementById("inner"), query) });
  const latest = useRef(scan);
  latest.current = scan;

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
    return () => {
      window.clearTimeout(rescan.current);
      rescan.current = 0;
      unpaint();
    };
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => latest.current(), query ? TYPING_MS : 0);
    return () => window.clearTimeout(timer);
  }, [query, current]);

  useEffect(() => {
    if (rescan.current) return;
    rescan.current = window.setTimeout(() => {
      rescan.current = 0;
      latest.current();
    }, RESCAN_MS);
  }, [size]);

  useEffect(() => {
    paint(found, at);
    const place = JSON.stringify([current, found.query, at]);
    const parent = found.matches[at]?.node.parentElement;
    if (shown.current === place) return;
    shown.current = place;
    if (!parent) return;
    const fold = parent.closest("details.sent");
    if (fold instanceof HTMLDetailsElement) fold.open = true;
    parent.scrollIntoView({ block: "center" });
  }, [found, at, current]);

  const step = (d: 1 | -1) => {
    if (found.query !== query) scan();
    else if (count) setCur((at + d + count) % count);
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      step(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setFind(false);
      document.getElementById("msgbox")?.focus();
    }
  };

  return (
    <div className="findbar" id="findbar" role="search">
      <input
        ref={input}
        id="findInput"
        value={query}
        placeholder={t("Find in this conversation")}
        aria-label={t("Find in this conversation")}
        onChange={(e) => {
          setQuery(e.target.value);
          setCur(0);
        }}
        onKeyDown={onKey}
      />
      <span className="fcount" id="findCount">
        {query && found.query === query ? (count ? t("{n} of {total}", { n: at + 1, total: count }) : t("no matches")) : ""}
      </span>
      <button type="button" aria-label={t("Previous match")} onClick={() => step(-1)}>
        &uarr;
      </button>
      <button type="button" aria-label={t("Next match")} onClick={() => step(1)}>
        &darr;
      </button>
      <button type="button" aria-label={t("Close find")} onClick={() => setFind(false)}>
        &times;
      </button>
    </div>
  );
}
