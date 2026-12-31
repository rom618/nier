import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import type { HookAddressOut, HookCheck, ListenerView, SecretOut } from "../api/types";
import { type FieldError, SECRET_MASK, callDot, fieldError, lastCallWords, maskAddress, portWords, refusalOf, reproved } from "../logic/listeners";
import { fail } from "../store/actions";
import { getHookAddress, listenerSecret, loadListeners, newListenerSecret, pasteListenerSecret, removeHookAddress, setHookAddress, updateListener } from "../store/listeners";
import { useStore } from "../store/store";
import { type PlainKey, t } from "../lang";
import { T } from "../lang/T";
import { IconLeft } from "./Icon";
import { SecretGoes, Seg, Why } from "./ListenerForm";
import { Btn, IconBtn, LinkBtn, useNow } from "./Primitives";

const PROOFS: { value: string; title: PlainKey; hint: PlainKey }[] = [
  { value: "given", title: "It has a field for a secret", hint: "Nier gives the secret, you paste it there" },
  { value: "pasted", title: "It gives me a secret", hint: "You paste it here" },
  { value: "address", title: "It only takes an address", hint: "The secret is then inside the address" },
];

const KINDS: { value: string; label: PlainKey }[] = [
  { value: "sha256", label: "SHA-256" },
  { value: "sha1", label: "SHA-1" },
  { value: "sha512", label: "SHA-512" },
  { value: "ed25519", label: "Public key" },
  { value: "plain", label: "Secret as is" },
];

function Head({ title, onBack }: { title: string; onBack: () => void }) {
  return (
    <div className="lsh">
      <IconBtn aria-label={t("Back to the listeners")} onClick={onBack}>
        <IconLeft />
      </IconBtn>
      <b>{title}</b>
    </div>
  );
}

const COPY = { idle: "Copy", done: "Copied", failed: "Not copied" } satisfies Record<string, PlainKey>;

function CopyBtn({ text }: { text: string }) {
  const [said, setSaid] = useState<keyof typeof COPY>("idle");
  const copy = () => void navigator.clipboard.writeText(text).then(
    () => setSaid("done"),
    () => setSaid("failed"),
  );
  return (
    <Btn small variant="ghost" onClick={copy}>
      {t(COPY[said])}
    </Btn>
  );
}

/** A value to copy elsewhere, hidden behind `mask` until asked for. */
function KeyRow({ label, value, mask, children }: { label: string; value: string | undefined; mask?: string; children?: ReactNode }) {
  const [shown, setShown] = useState(false);
  return (
    <div className="hw" role="group" aria-label={label}>
      <span className="lft">{label}</span>
      <div className="keyrow">
        <code className={mask === SECRET_MASK && !shown ? "dots" : undefined}>{value === undefined ? "" : mask && !shown ? mask : value}</code>
        {mask && (
          <Btn small variant="ghost" onClick={() => setShown(!shown)}>
            {shown ? t("Hide") : t("Show")}
          </Btn>
        )}
        {value !== undefined && <CopyBtn text={value} />}
        {children}
      </div>
    </div>
  );
}

export function ListenerConnect({ listener: l, onBack }: { listener: ListenerView; onBack: () => void }) {
  const [sent, setSent] = useState<SecretOut | null>(null);
  const [error, setError] = useState<FieldError | null>(null);
  const [byHand, setByHand] = useState(false);
  /** The proof chosen that would delete the pasted secret, not yet confirmed. */
  const [asked, setAsked] = useState<string | null>(null);
  const topic = useStore((s) => s.topics.find((t) => t.threads.some((x) => x.id === l.thread_id))?.id);
  const now = useNow(30_000);
  useEffect(() => {
    listenerSecret(l.id)
      .then(setSent)
      .catch((e) => setError(fieldError(fail(e))));
  }, [l.id, l.proof, l.secret_set]);
  const act = async (run: () => Promise<unknown>) => {
    setError(null);
    try {
      await run();
      if (topic !== undefined) await loadListeners(topic);
      return true;
    } catch (e) {
      setError(fieldError(fail(e)));
      return false;
    }
  };
  const save = (proof: string, check: HookCheck | null | undefined) => act(() => updateListener(l.id, reproved(l, proof, check)));
  const prove = (proof: string) => save(proof, proof === "address" ? null : l.check);
  const choose = (proof: string) => {
    if (l.proof === "pasted" && l.secret_set && proof !== "pasted") return setAsked(proof);
    setAsked(null);
    void prove(proof);
  };
  if (byHand) return <ByHand l={l} error={error} save={(check) => save(l.proof!, check)} onBack={onBack} onDone={() => setByHand(false)} />;
  const address = l.proof === "address";
  const current = sent && sent.address.split("/hook/")[1]?.includes("/") === address ? sent : null;
  return (
    <div className="lpage">
      <Head title={l.name} onBack={onBack} />
      <div className="ibody lform">
        <KeyRow key={`address-${l.proof}`} label={t("Address")} value={current?.address} mask={address && current ? maskAddress(current.address) : undefined} />
        {l.port_error && (
          <p className="bad lft" role="alert">
            {t("Cannot be used from outside: {why}", { why: portWords(l.port_error) })}
          </p>
        )}
        <div className="hw">
          <span className="lft">{t("How does the site prove itself?")}</span>
          <div className="rds" role="radiogroup" aria-label={t("How does the site prove itself?")}>
            {PROOFS.map((p) => (
              <button type="button" key={p.value} role="radio" aria-checked={l.proof === p.value} className={l.proof === p.value ? "ltick rd on" : "ltick rd"} onClick={() => choose(p.value)}>
                <i className="cb" />
                <span>
                  {t(p.title)}
                  <small>{t(p.hint)}</small>
                </span>
              </button>
            ))}
          </div>
          {asked && (
            <SecretGoes
              className="warnbox in"
              onKeep={() => setAsked(null)}
              onDelete={() => {
                setAsked(null);
                void prove(asked);
              }}
            />
          )}
        </div>
        {l.proof === "given" && (
          <>
            <KeyRow label={t("Secret")} value={current?.secret ?? undefined} mask={SECRET_MASK} />
            <p className="lft">{t("Paste both in the site. If it asks for a header name, any name works.")}</p>
          </>
        )}
        {l.proof === "pasted" && <Paste l={l} fromSite={current?.secret ?? undefined} save={(secret) => act(() => pasteListenerSecret(l.id, secret))} />}
        {address && (
          <p className="lft">
            <b className="attn">{t("Anyone who sees this address can send signals.")}</b> {t("Choose this only if the site offers nothing else.")}
          </p>
        )}
        <div className="hw">
          <span className="lft">{t("Last call")}</span>
          <div className="lcall">
            <i className={`dot ${callDot(l) === "attn" ? "" : callDot(l)}`} />
            {lastCallWords(l, now)}
          </div>
        </div>
        {!address && (
          <LinkBtn className="hand" onClick={() => setByHand(true)}>
            {t("Set it by hand")}
          </LinkBtn>
        )}
        {error && (
          <p className="bad lft" role="alert">
            {error.why}
          </p>
        )}
      </div>
      <div className="lfoot">
        <p />
        {l.proof !== "pasted" && (
          <Btn small onClick={() => void act(async () => setSent(await newListenerSecret(l.id)))}>
            {address ? t("New address") : t("New secret")}
          </Btn>
        )}
        <Btn small variant="primary" onClick={onBack}>
          {t("Done##listener")}
        </Btn>
      </div>
    </div>
  );
}

function Paste({ l, fromSite, save }: { l: ListenerView; fromSite: string | undefined; save: (secret: string) => Promise<boolean> }) {
  const [text, setText] = useState("");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void save(text).then((ok) => ok && setText(""));
  };
  return (
    <>
      {fromSite !== undefined && <KeyRow label={t("The secret the site sent")} value={fromSite} mask={SECRET_MASK} />}
      <form className="hw" onSubmit={submit}>
        <span className="lft">{t("The secret the site gave")}</span>
        <div className="keyrow">
          <input className="code" type="password" autoComplete="off" aria-label={t("The secret the site gave")} placeholder={l.secret_set ? t("Saved. Paste here to replace it") : t("Paste it here")} value={text} onChange={(e) => setText(e.target.value)} />
          <Btn small type="submit">
            {t("Save")}
          </Btn>
        </div>
      </form>
      <p className="lft">{t("Kept in a private file on this computer. Agents are refused it.")}</p>
    </>
  );
}

type ByHandProps = { l: ListenerView; error: FieldError | null; save: (check: HookCheck | null) => Promise<boolean>; onBack: () => void; onDone: () => void };

function ByHand({ l, error, save, onBack, onDone }: ByHandProps) {
  const [header, setHeader] = useState(l.check?.header ?? "");
  const [text, setText] = useState(l.check?.text ?? "{body}");
  const [kind, setKind] = useState(l.check?.kind ?? "sha256");
  const refused = refusalOf(l);
  const apply = async (check: HookCheck | null) => {
    if (await save(check)) onDone();
  };
  const done = () => {
    if (!header.trim() && !l.check) return onDone();
    void apply({ header, kind, text: kind === "plain" ? null : text });
  };
  return (
    <div className="lpage">
      <Head title={l.name} onBack={onBack} />
      <div className="ibody lform">
        {refused && (
          <div className="warnbox in">
            <div>
              <b>{refused.title}</b>
              {refused.headers.length > 0 ? (
                <>
                  {t("It had the headers")}{" "}
                  {refused.headers.map((h, i) => (
                    <span key={h}>
                      {i > 0 && ", "}
                      <code>{h}</code>
                    </span>
                  ))}
                </>
              ) : (
                refused.text
              )}
            </div>
          </div>
        )}
        <p className="lft">{t("Nier knows the usual ways. For another one, the site's documentation gives these.")}</p>
        <label>
          {t("Header that holds the signature")}
          <input className="code" value={header} onChange={(e) => setHeader(e.target.value)} />
          <Why error={error} field="check.header" />
        </label>
        {kind !== "plain" && (
          <label title={t("{body} is what was sent. {time:NAME} is a header with the time: a call older than 5 minutes is refused", { body: "{body}", "time:NAME": "{time:NAME}" })}>
            {t("What the site signs")}
            <input className="code" value={text} onChange={(e) => setText(e.target.value)} />
            <Why error={error} field="check.text" />
          </label>
        )}
        <Seg mini label={t("How")} options={KINDS.map((o) => ({ value: o.value, label: t(o.label) }))} value={kind} onChange={setKind} />
        {error && !["check.header", "check.text"].includes(error.field) && (
          <p className="bad lft" role="alert">
            {error.why}
          </p>
        )}
      </div>
      <div className="lfoot">
        <p>{t("Only this proof is then accepted.")}</p>
        <Btn small variant="ghost" onClick={() => void apply(null)}>
          {t("Back to automatic")}
        </Btn>
        <Btn small variant="primary" onClick={done}>
          {t("Done##listener")}
        </Btn>
      </div>
    </div>
  );
}

export function ListenerOutside({ onBack }: { onBack: () => void }) {
  const [hook, setHook] = useState<HookAddressOut | null>(null);
  const [url, setUrl] = useState("");
  const [error, setError] = useState<FieldError | null>(null);
  const take = (h: HookAddressOut) => {
    setHook(h);
    setUrl(h.url ?? "");
  };
  const act = (run: () => Promise<HookAddressOut>) => {
    setError(null);
    run()
      .then(take)
      .catch((e) => setError(fieldError(fail(e))));
  };
  useEffect(() => act(getHookAddress), []);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    act(() => setHookAddress(url));
  };
  return (
    <form className="lpage" onSubmit={submit}>
      <Head title={t("Webhooks from outside")} onBack={onBack} />
      <div className="ibody lform">
        <label>
          {t("Your outside address")}
          <input className="code" placeholder="https://" value={url} onChange={(e) => setUrl(e.target.value)} />
          <Why error={error} field="url" />
        </label>
        <KeyRow label={t("Your tunnel or proxy must lead to")} value={hook ? `http://127.0.0.1:${hook.port}` : undefined} />
        {hook && (
          <div className="lcall">
            <i className={`dot ${hook.status === "open" ? "ok" : hook.status === "error" ? "bad" : "hollow"}`} />
            {hook.status === "open" ? t("Open, for webhooks only") : hook.status === "error" ? portWords(hook.error ?? "") : t("Closed##port")}
          </div>
        )}
        {hook && (
          <p className="lft">
            <T k="<b>Never lead it to port {port}:</b> that is the whole app." v={{ port: hook.app_port }} tags={{ b: (text) => <b className="attn">{text}</b> }} />
          </p>
        )}
        <p className="lft">{t("Nier opens no tunnel itself. Remove the address and this port closes.")}</p>
        {error && error.field !== "url" && (
          <p className="bad lft" role="alert">
            {error.why}
          </p>
        )}
      </div>
      <div className="lfoot">
        <p />
        {hook?.url && (
          <Btn small variant="ghost" onClick={() => act(() => removeHookAddress().then(getHookAddress))}>
            {t("Remove")}
          </Btn>
        )}
        <Btn small variant="primary" type="submit">
          {t("Save")}
        </Btn>
      </div>
    </form>
  );
}
