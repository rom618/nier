import { useEffect, useRef, useState } from "react";
import type { PairView } from "../api/types";
import { countdown } from "../logic/phones";
import { fail, setModal, toast } from "../store/actions";
import { pairPhone } from "../store/phones";
import { useStore } from "../store/store";
import { Btn, Modal, useNow } from "./Primitives";
import { t } from "../lang";

/** Where each system the server runs on keeps the settings, and how Nier restarts there; a Mac is not in the list. */
const SYSTEMS: Record<string, { settings: string; restart: string }> = {
  linux: { settings: "~/.config/nier/nier.env", restart: "systemctl --user restart nier" },
  windows: { settings: "%USERPROFILE%\\.config\\nier\\nier.env", restart: "nier service restart nier" },
};

const setup = ({ settings, restart }: { settings: string; restart: string }): { title: string; note?: string; command?: string }[] => [
  { title: t("Install Tailscale on this computer and the phone"), note: t("Free private network; sign in to the same account on both") },
  { title: t("Run this in a terminal"), note: t("It prints the address for step 3"), command: "tailscale serve --bg 7342" },
  { title: t("Add two lines to {file}", { file: settings }), command: "NIER_HTTP_EXTRA=127.0.0.1:7342\nNIER_PHONE_URL=https://desk.example.ts.net" },
  { title: t("Restart Nier"), command: restart },
];

function CopyBtn({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  const copy = () =>
    void navigator.clipboard.writeText(text).then(
      () => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      },
      (e: unknown) => toast(t("Could not copy: {error}", { error: fail(e) })),
    );
  return (
    <Btn small onClick={copy}>
      {copied ? t("Copied") : label}
    </Btn>
  );
}

function Steps({ os }: { os: string }) {
  return (
    <ol className="phsteps">
      {setup(SYSTEMS[os]).map((s, i) => (
        <li key={s.title}>
          <span className="optn">{i + 1}</span>
          <div>
            <b>{s.title}</b>
            {s.note && <p className="phmuted">{s.note}</p>}
            {s.command && (
              <div className="phcmd">
                <code>{s.command}</code>
                <CopyBtn text={s.command} label={t("Copy")} />
              </div>
            )}
          </div>
        </li>
      ))}
    </ol>
  );
}

function Scan({ code, busy, onNew }: { code: PairView; busy: boolean; onNew: () => void }) {
  const left = countdown(code.expires - useNow());
  const renew = (
    <Btn small loading={busy} onClick={onNew}>
      {t("New code")}
    </Btn>
  );
  if (!left)
    return (
      <div className="phgone">
        <b>{t("This code no longer works")}</b>
        {renew}
      </div>
    );
  return (
    <div className="phscan">
      <img className="phqr" alt={t("Code to scan")} src={`data:image/svg+xml,${encodeURIComponent(code.svg)}`} />
      <div className="phtext">
        <b>{t("Scan it with the phone's camera")}</b>
        <p className="phmuted">{t("Works once, for {left} more. Tailscale must be on.", { left })}</p>
        <p className="phwarn">{t("Whoever holds the phone unlocked can give your agents orders.")}</p>
        <div className="acts">
          <CopyBtn text={code.url} label={t("Copy the link")} />
          {renew}
        </div>
      </div>
    </div>
  );
}

/** The code, or why there is none: `null` access is off. */
function usePairing() {
  const [offer, setOffer] = useState<{ code: PairView | null } | { error: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const asked = useRef(false);
  const ask = async () => {
    setBusy(true);
    try {
      setOffer({ code: await pairPhone() });
    } catch (e) {
      setOffer({ error: t("Could not make a code: {error}", { error: fail(e) }) });
    }
    setBusy(false);
  };
  useEffect(() => {
    if (asked.current) return;
    asked.current = true;
    void ask();
  }, []);
  return { offer, busy, ask };
}

export function AddPhone({ os }: { os: string }) {
  const { offer, busy, ask } = usePairing();
  const joined = useStore((s) => s.phoneJoined);
  const [before] = useState(joined);
  const connected = joined === before ? null : joined;
  const off = offer !== null && "code" in offer && offer.code === null;
  const unset = off && !(os in SYSTEMS);
  const close = () => setModal(null);
  const retry = () => void ask();
  return (
    <Modal id="addPhone" onClose={close}>
      <div className="mbox phbox">
        <div className="phhead">
          <h2>{off ? t("Phone access is off") : t("Add a phone")}</h2>
          <p className="phmuted">{unset ? t("Not set up on a Mac yet: a phone that comes through Tailscale is refused there today") : off ? t("Four steps, once") : t("This window tells you when the phone is connected")}</p>
        </div>
        <div className="phbody">
          {connected ? (
            <div className="phgone" role="status">
              <span className="phbig" aria-hidden="true">
                {"\u2713"}
              </span>
              <b>{t("{name} is connected", { name: connected.name })}</b>
            </div>
          ) : (
            <>
              {off && !unset && <Steps os={os} />}
              {offer && "code" in offer && offer.code && <Scan key={offer.code.url} code={offer.code} busy={busy} onNew={retry} />}
              {offer && "error" in offer && (
                <p className="bad" role="alert">
                  {offer.error}
                </p>
              )}
            </>
          )}
        </div>
        <div className="acts end">
          <Btn autoFocus variant={connected ? "primary" : "plain"} onClick={close}>
            {t("Close")}
          </Btn>
          {!connected && !unset && (off || (offer && "error" in offer)) && (
            <Btn variant="primary" loading={busy} onClick={retry}>
              {t("Try again")}
            </Btn>
          )}
        </div>
      </div>
    </Modal>
  );
}
