import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { HookAddressOut, ListenerView, Thread, Topic } from "../api/types";
import { type Source, actionCount, kindWords, portWords, shortWhen, signalCount, statusWords, summaryWords, switchOf } from "../logic/listeners";
import { fail, setModal } from "../store/actions";
import { getHookAddress, loadListeners, removeListener, switchListener } from "../store/listeners";
import { useStore } from "../store/store";
import { type PlainKey, t } from "../lang";
import { T } from "../lang/T";
import { IconMore } from "./Icon";
import { ListenerConnect, ListenerOutside } from "./ListenerConnect";
import { ListenerForm } from "./ListenerForm";
import { ListenerHistory } from "./ListenerHistory";
import { Btn, IconBtn, MenuWrap, Modal, useNow } from "./Primitives";

type Page =
  | { name: "list" }
  | { name: "add"; source: Source }
  | { name: "edit"; id: number; from: "list" | "history" }
  | { name: "history"; id: number }
  | { name: "connect"; id: number }
  | { name: "outside" };

const EMPTY: { source: Source; title: PlainKey; hint: PlainKey }[] = [
  { source: "webhook", title: "When a webhook arrives", hint: "From any site or script" },
  { source: "command", title: "When a command answers something new", hint: "A page changes, a server answers again" },
  { source: "file", title: "When a file changes", hint: "An export arrives, a report is ready" },
];

export function ListenersWindow({ topic, thread }: { topic: Topic; thread: Thread }) {
  const list = useStore((s) => s.listeners[topic.id]);
  const still = useStore((s) => s.readOnly || s.phone);
  const [page, setPage] = useState<Page>({ name: "list" });
  // A call without proof that was not written tells nothing.
  const tick = useNow(30_000);
  useEffect(() => {
    void loadListeners(topic.id);
  }, [topic.id, tick]);
  const toList = () => setPage({ name: "list" });
  const listener = "id" in page ? list?.find((l) => l.id === page.id) : undefined;
  const shown: Page = "id" in page && !listener ? { name: "list" } : page;
  const saved = (view: ListenerView) => {
    void loadListeners(topic.id);
    if (shown.name === "add" && view.source === "webhook") setPage({ name: "connect", id: view.id });
    else if (shown.name === "edit" && shown.from === "history") setPage({ name: "history", id: view.id });
    else toList();
  };
  return createPortal(
    <Modal id="listeners" className="lmodal" onClose={() => setModal(null)}>
      <div className={`mbox ${shown.name === "history" || (shown.name === "list" && list?.length) ? "wide lbig" : shown.name === "list" ? "" : "half"}`}>
        {shown.name === "list" && <List topic={topic} list={list} still={still} go={setPage} />}
        {(shown.name === "add" || shown.name === "edit") && (
          <ListenerForm
            listener={listener ?? null}
            source={shown.name === "add" ? shown.source : "webhook"}
            thread={(listener && topic.threads.find((x) => x.id === listener.thread_id)) || thread}
            onSaved={saved}
            onCancel={() => setPage(shown.name === "edit" && shown.from === "history" ? { name: "history", id: shown.id } : { name: "list" })}
          />
        )}
        {shown.name === "history" && listener && (
          <ListenerHistory listener={listener} still={still} onBack={toList} onEdit={() => setPage({ name: "edit", id: listener.id, from: "history" })} onConnect={() => setPage({ name: "connect", id: listener.id })} />
        )}
        {shown.name === "connect" && listener && <ListenerConnect listener={listener} onBack={toList} />}
        {shown.name === "outside" && <ListenerOutside onBack={toList} />}
      </div>
    </Modal>,
    document.body,
  );
}

function List({ topic, list, still, go }: { topic: Topic; list: ListenerView[] | undefined; still: boolean; go: (page: Page) => void }) {
  const head = (
    <b>
      <T k="Listeners <of>of {topic}</of>" v={{ topic: topic.name }} tags={{ of: (text) => <span>{text}</span> }} />
    </b>
  );
  if (!list) return <div className="lsh">{head}</div>;
  if (!list.length)
    return (
      <>
        <div className="lsh">{head}</div>
        <div className="lempty">
          <p>{still ? t("No listener in this topic.") : t("Nier can wait for something, then prompt the agent or run a command.")}</p>
          {!still && (
            <ul>
              {EMPTY.map((e) => (
                <li key={e.source}>
                  <button type="button" className="opt" onClick={() => go({ name: "add", source: e.source })}>
                    <span className="optl">
                      {t(e.title)}
                      <small>{t(e.hint)}</small>
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      </>
    );
  return (
    <>
      <div className="lsh">
        {head}
        {!still && (
          <Btn small variant="primary" onClick={() => go({ name: "add", source: "webhook" })}>
            {t("Add a listener")}
          </Btn>
        )}
      </div>
      <Table topic={topic.id} list={list} still={still} go={go} />
      {!still && <Outside onChange={() => go({ name: "outside" })} />}
    </>
  );
}

function Table({ topic, list, still, go }: { topic: number; list: ListenerView[]; still: boolean; go: (page: Page) => void }) {
  const [error, setError] = useState<string | null>(null);
  const now = useNow(30_000);
  const act = (run: () => Promise<unknown>) => {
    setError(null);
    void run()
      .then(() => loadListeners(topic))
      .catch((e) => setError(fail(e)));
  };
  return (
    <div className="lscroll">
      {error && (
        <p className="bad lerr" role="alert">
          {error}
        </p>
      )}
      <table className="lst">
        <thead>
          <tr>
            <th className="c1">{t("Listener")}</th>
            <th className="c2">{t("Status")}</th>
            <th className="c4">{t("Today")}</th>
            <th className="c3">{t("Last signal")}</th>
            {!still && <th />}
          </tr>
        </thead>
        <tbody>
          {list.map((l) => (
            <Row key={l.id} l={l} now={now} still={still} go={go} act={act} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Row({ l, now, still, go, act }: { l: ListenerView; now: number; still: boolean; go: (page: Page) => void; act: (run: () => Promise<unknown>) => void }) {
  const [asking, setAsking] = useState(false);
  const status = statusWords(l, now);
  const last = l.last_signal;
  const flip = switchOf(l);
  return (
    <tr data-listener={l.name}>
      <td>
        <button type="button" className="nm" onClick={() => go({ name: "history", id: l.id })}>
          {l.name}
        </button>
        <small>{kindWords(l)}</small>
      </td>
      <td>
        <span className={`stt ${status.tone ?? ""}`}>
          <i className={`dot ${status.dot === "attn" ? "" : status.dot}`} />
          {status.text}
        </span>
        {status.sub && <small>{status.sub}</small>}
      </td>
      <td className="nowrap">
        {signalCount(l.today.signals)}
        {l.today.signals > 0 && <small>{actionCount(l)}</small>}
      </td>
      <td>
        {last ? shortWhen(last.ts, now) : t("none yet")}
        {last && <small>{summaryWords(last.summary)}</small>}
      </td>
      {!still && (
        <td className="lacts">
          {asking ? (
            <>
              <Btn small variant="ghost" onClick={() => setAsking(false)}>
                {t("Keep")}
              </Btn>
              <Btn small variant="primary" onClick={() => act(() => removeListener(l.id))}>
                {t("Remove")}
              </Btn>
            </>
          ) : (
            <>
              <Btn small variant="ghost" onClick={() => act(() => switchListener(l.id, flip.to))}>
                {t(flip.label)}
              </Btn>
              <RowMenu l={l} onEdit={() => go({ name: "edit", id: l.id, from: "list" })} onSwitch={(to) => act(() => switchListener(l.id, to))} onRemove={() => setAsking(true)} />
            </>
          )}
        </td>
      )}
    </tr>
  );
}

function RowMenu({ l, onEdit, onSwitch, onRemove }: { l: ListenerView; onEdit: () => void; onSwitch: (to: "on" | "off") => void; onRemove: () => void }) {
  return (
    <MenuWrap
      trigger={({ open, toggle }) => (
        <IconBtn aria-label={t("More")} title={t("Edit, turn off, remove")} aria-haspopup="true" aria-expanded={open} onClick={toggle}>
          <IconMore />
        </IconBtn>
      )}
    >
      {(close) => {
        const pick = (run: () => void) => () => {
          close();
          run();
        };
        return (
          <>
            <button type="button" role="menuitem" onClick={pick(onEdit)}>
              {t("Edit")}
            </button>
            <button type="button" role="menuitem" onClick={pick(() => onSwitch(l.off_by ? "on" : "off"))}>
              {l.off_by ? t("Turn on") : t("Turn off")}
            </button>
            <button type="button" role="menuitem" onClick={pick(onRemove)}>
              {t("Remove")}
            </button>
          </>
        );
      }}
    </MenuWrap>
  );
}

function Outside({ onChange }: { onChange: () => void }) {
  const [hook, setHook] = useState<HookAddressOut | null>(null);
  const [error, setError] = useState<string | null>(null);
  const tick = useNow(30_000);
  useEffect(() => {
    getHookAddress()
      .then(setHook)
      .catch((e) => setError(fail(e)));
  }, [tick]);
  return (
    <div className="lsf">
      {error ? (
        <span className="bad">{error}</span>
      ) : (
        <span>
          {t("Webhooks from outside:")} {hook && <b>{hook.url ?? t("not set")}</b>}
          {hook?.status === "error" && <span className="bad" role="alert">{t(", cannot be used: {why}", { why: portWords(hook.error ?? "") })}</span>}
        </span>
      )}
      <Btn small variant="ghost" onClick={onChange}>
        {hook?.url ? t("Change") : t("Set up")}
      </Btn>
    </div>
  );
}
