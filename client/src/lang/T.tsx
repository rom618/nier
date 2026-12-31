import { Fragment, type ReactNode } from "react";
import { type Key, type Names, type Tags, type Vals, fill, line } from ".";

type Props<K extends Key> = { k: K; tags: Record<Tags<K>, (inner: string) => ReactNode> } & ([Names<K>] extends [never] ? { v?: undefined } : { v: Vals<K> });

/** A sentence with a link or bold inside. Tags are cut before the values go in, so a value holding `<b>` stays text. */
export function T<K extends Key>({ k, v, tags }: Props<K>) {
  const parts = line(k).split(/<(\w+)>(.*?)<\/\1>/);
  const wrap = tags as Record<string, (inner: string) => ReactNode>;
  return (
    <>
      {parts.map((part, i) => {
        if (i % 3 === 0) return fill(part, v);
        return i % 3 === 1 ? <Fragment key={i}>{wrap[part](fill(parts[i + 1], v))}</Fragment> : null;
      })}
    </>
  );
}
