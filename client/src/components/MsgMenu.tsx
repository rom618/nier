import { fillComposer, openRewindAt, startSplit, toast } from "../store/actions";
import { rangeLabel } from "../logic/split";
import { useStore } from "../store/store";
import { MenuWrap } from "./Primitives";
import { t } from "../lang";

export interface MsgMenuProps {
  text: string;
  rewindId: number | null;
  user: boolean;
  app?: boolean;
  split?: { topic: number; thread: number; event: number } | null;
}

const quote = (text: string) =>
  text
    .trim()
    .split("\n")
    .map((l) => (l ? `> ${l}` : ">"))
    .join("\n") + "\n\n";

export function MsgMenu({ text, rewindId, user, app, split }: MsgMenuProps) {
  const readOnly = useStore((s) => s.readOnly);
  const copy = () => {
    const done = navigator.clipboard?.writeText(text);
    if (!done) return toast(t("Copy is not available here"));
    done.then(
      () => toast(t("Copied")),
      () => toast(t("Copy failed")),
    );
  };
  return (
    <MenuWrap
      menuClass="msgm"
      trigger={({ open, toggle }) => (
        <button type="button" className="mdots" aria-label={t("Message options")} aria-haspopup="true" aria-expanded={open} onClick={toggle}>
          <span aria-hidden="true">{"⋯"}</span>
        </button>
      )}
    >
      {(close) => (
        <>
          {rewindId !== null && !readOnly && (
            <button
              role="menuitem"
              data-act="rewind-here"
              onClick={() => {
                close();
                openRewindAt(rewindId);
              }}
            >
              {user || app ? t("Rewind to before this") : t("Rewind to here")}
            </button>
          )}
          <button
            role="menuitem"
            data-act="copy-msg"
            onClick={() => {
              close();
              copy();
            }}
          >
            {t("Copy text")}
          </button>
          {!readOnly && (
          <button
            role="menuitem"
            data-act="quote-msg"
            onClick={() => {
              close();
              window.dispatchEvent(new CustomEvent("nier-quote-composer", { detail: quote(text) }));
            }}
          >
            {t("Quote in reply")}
          </button>
          )}
          {split && !readOnly && (
            <button
              role="menuitem"
              data-act="split-here"
              onClick={() => {
                close();
                startSplit(split.topic, { thread_id: split.thread, from_event: split.event, label: rangeLabel(text) });
              }}
            >
              {t("Split from here...")}
            </button>
          )}
          {user && !readOnly && (
            <button
              role="menuitem"
              data-act="reuse-msg"
              onClick={() => {
                close();
                fillComposer(text);
              }}
            >
              {t("Send again (put in box)")}
            </button>
          )}
        </>
      )}
    </MenuWrap>
  );
}
