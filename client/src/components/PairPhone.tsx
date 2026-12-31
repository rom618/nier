import { type FormEvent, useState } from "react";
import { pairCodeOf } from "../logic/phones";
import { connectPhone } from "../store/phones";
import { Btn } from "./Primitives";
import { t } from "../lang";

type Stage = "ask" | "expired" | "connected";

/** What a phone shows after scanning the code, before it may see anything else. */
export function PairPhone({ code }: { code: string }) {
  const [stage, setStage] = useState<Stage>("ask");
  const [name, setName] = useState("");
  const [link, setLink] = useState("");
  const [why, setWhy] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const connect = async (with_: string | null) => {
    if (with_ === null) return setWhy(t("This is not a link from Add a phone."));
    setBusy(true);
    setWhy(null);
    const no = await connectPhone(with_, name.trim());
    setBusy(false);
    if (no === null) return setStage("connected");
    if (!no.expired) return setWhy(no.why);
    if (stage === "expired") setWhy(t("That link no longer works either."));
    setStage("expired");
  };
  const submit = (with_: string | null) => (e: FormEvent) => {
    e.preventDefault();
    void connect(with_);
  };
  const problem = why && (
    <p className="bad" role="alert">
      {why}
    </p>
  );
  if (stage === "connected")
    return (
      <main className="phs">
        <span className="phbig" aria-hidden="true">
          {"\u2713"}
        </span>
        <h2>{t("Connected")}</h2>
        <p>{t("Keep Nier on your Home Screen: tap Share, then Add to Home Screen.")}</p>
        <Btn variant="primary" onClick={() => location.reload()}>
          {t("Open Nier")}
        </Btn>
      </main>
    );
  if (stage === "expired")
    return (
      <main className="phs">
        <h2>{t("This code no longer works")}</h2>
        <p>{t("At the computer, open Settings, then Add a phone.")}</p>
        <form onSubmit={submit(pairCodeOf(link))}>
          <label>
            {t("Or paste the new link")}
            <input inputMode="url" value={link} placeholder="https://" autoComplete="off" onChange={(e) => setLink(e.target.value)} />
          </label>
          {problem}
          <Btn variant="primary" type="submit" disabled={!link.trim()} loading={busy}>
            {t("Connect")}
          </Btn>
        </form>
      </main>
    );
  return (
    <main className="phs">
      <h2>{t("Connect this phone to Nier")}</h2>
      <form onSubmit={submit(code)}>
        <label>
          {t("Name of this phone")}
          <input value={name} autoComplete="off" onChange={(e) => setName(e.target.value)} />
        </label>
        <div className="phmay">
          <span className="phmuted">{t("It can")}</span>
          <span>{t("read, answer, write to agents")}</span>
          <span className="phmuted">{t("It cannot")}</span>
          <span>{t("run scripts, change settings")}</span>
        </div>
        {problem}
        <Btn variant="primary" type="submit" disabled={!name.trim()} loading={busy}>
          {t("Connect")}
        </Btn>
      </form>
    </main>
  );
}
