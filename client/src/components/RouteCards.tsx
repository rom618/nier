import { Fragment, useMemo, useState } from "react";
import type { Item } from "../api/types";
import { replyGroups } from "../logic/route";
import { pickItem, sendAll, sendRoute, startRoutePick } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, LinkBtn, useMobile } from "./Primitives";

export function routeItems(items: Item[], topic: number | null): Item[] {
  return items.filter((i) => i.kind === "route" && !i.closed && i.topic_id === topic);
}

function Card({ item, edit, setEdit, failed }: { item: Item; edit: string | null; setEdit: (text: string | null) => void; failed?: string }) {
  const choices = item.choices ?? [];
  const send = choices.findIndex((c) => c.id !== "dismiss");
  const dismiss = choices.findIndex((c) => c.id === "dismiss");
  const picked = useStore((s) => !!s.picks[item.id]);
  const text = edit ?? undefined;
  const similar = item.similar;
  const note = item.what === "note";
  return (
    <div className={`routecard${note ? " note" : ""}`} data-route={item.id}>
      <div className="rctext">
        {note && <span className="tag">Note</span>}
        {item.text}
      </div>
      {edit === null ? (
        item.body && <pre className="rcbody">{item.body}</pre>
      ) : (
        <textarea className="rcedit" aria-label="Message to send" value={edit} autoFocus onChange={(e) => setEdit(e.target.value)} />
      )}
      {similar && (
        <div className="rcsim" data-similar={similar.name}>
          <span>
            Similar: <b>{similar.name}</b>, send there?
          </span>
          <LinkBtn data-act="route-similar" disabled={picked} onClick={() => void sendRoute(item, similar.topic_id, text)}>
            Send to {similar.name}
          </LinkBtn>
        </div>
      )}
      {note && <div className="rcsim">No work asked. {item.name} reads it with the next message it gets.</div>}
      {failed && (
        <div className="rcfail" role="alert">
          Not sent: {failed}
        </div>
      )}
      <div className="rcacts">
        {send >= 0 && (
          <Btn variant="primary" data-act="route-send" disabled={picked || edit?.trim() === ""} onClick={() => void (edit === null ? pickItem(item, send, "") : sendRoute(item, undefined, edit))}>
            {choices[send].label}
          </Btn>
        )}
        <LinkBtn data-act="route-edit" disabled={picked} onClick={() => setEdit(edit === null ? (item.body ?? "") : null)}>
          {edit === null ? "Edit" : "Cancel edit"}
        </LinkBtn>
        <LinkBtn data-act="route-elsewhere" disabled={picked} onClick={() => startRoutePick(item, text)}>
          Send elsewhere
        </LinkBtn>
        {dismiss >= 0 && (
          <LinkBtn data-act="route-dismiss" disabled={picked} onClick={() => void pickItem(item, dismiss, "")}>
            {choices[dismiss].label}
          </LinkBtn>
        )}
      </div>
    </div>
  );
}

export function RouteCards({ topic }: { topic: number | null }) {
  const items = useStore((s) => s.items);
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const picks = useStore((s) => s.picks);
  const mobile = useMobile();
  const [edits, setEdits] = useState<Record<number, string | null>>({});
  const [failed, setFailed] = useState<Record<number, string>>({});
  const list = useMemo(() => routeItems(items, topic), [items, topic]);
  if (!list.length) return null;
  const all = async (group: Item[]) => {
    setFailed({});
    setFailed(await sendAll(group.map((item) => ({ item, text: edits[item.id] ?? undefined }))));
  };
  return (
    <div className="routecards" id="routecards">
      {replyGroups(list, events ?? []).map((group) => {
        const sendThem = group.length > 1 && (
          <Btn data-act="route-send-all" disabled={group.some((i) => !!picks[i.id] || edits[i.id]?.trim() === "")} onClick={() => void all(group)}>
            Send all
          </Btn>
        );
        return (
          <Fragment key={group[0].id}>
            {!mobile && sendThem}
            {group.map((i) => (
              <Card key={i.id} item={i} edit={edits[i.id] ?? null} setEdit={(text) => setEdits((e) => ({ ...e, [i.id]: text }))} failed={failed[i.id]} />
            ))}
            {mobile && sendThem}
          </Fragment>
        );
      })}
    </div>
  );
}
