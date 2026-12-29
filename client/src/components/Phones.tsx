import { useEffect, useState } from "react";
import type { PhoneRow, PhonesView } from "../api/types";
import { accessLine, phoneLine } from "../logic/phones";
import { fail, setModal } from "../store/actions";
import { loadPhones, removePhone } from "../store/phones";
import { useStore } from "../store/store";
import { AddPhone } from "./AddPhone";
import { Btn, SetRow } from "./Primitives";

function Phone({ phone, asking, onAsk, onRemove }: { phone: PhoneRow; asking: boolean; onAsk: (ask: boolean) => void; onRemove: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const remove = async () => {
    setBusy(true);
    await onRemove();
    setBusy(false);
  };
  const title = (
    <>
      {phone.name} {phone.refused_at != null && <span className="tag bad">refused</span>}
    </>
  );
  return (
    <SetRow title={title} hint={phoneLine(phone, Date.now())}>
      {asking ? (
        <div className="acts">
          <span className="setv">Its agents keep working</span>
          <Btn small variant="ghost" onClick={() => onAsk(false)}>
            Keep
          </Btn>
          <Btn small variant="primary" loading={busy} onClick={() => void remove()}>
            Remove
          </Btn>
        </div>
      ) : (
        <Btn small onClick={() => onAsk(true)}>
          Remove
        </Btn>
      )}
    </SetRow>
  );
}

export function Phones() {
  const [view, setView] = useState<PhonesView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState<number | null>(null);
  const adding = useStore((s) => s.modal === "addPhone");
  const joined = useStore((s) => s.phoneJoined);
  const load = () =>
    loadPhones()
      .then((v) => {
        setView(v);
        setError(null);
      })
      .catch((e) => setError(`Could not read the phones: ${fail(e)}`));
  useEffect(() => {
    void load();
  }, [adding, joined]);
  const remove = async (id: number) => {
    try {
      await removePhone(id);
      setAsking(null);
      await load();
    } catch (e) {
      setError(`Could not remove the phone: ${fail(e)}`);
    }
  };
  if (!view && !error) return null;
  return (
    <>
      <h3 className="seth">Phones</h3>
      {error && (
        <p className="bad" role="alert">
          {error}
        </p>
      )}
      {view && (
        <div id="phones">
          <SetRow title="Phone access" hint={accessLine(view)}>
            <Btn variant="primary" id="addPhoneBtn" onClick={() => setModal("addPhone")}>
              Add a phone
            </Btn>
          </SetRow>
          {view.phones.map((p) => (
            <Phone key={p.id} phone={p} asking={asking === p.id} onAsk={(ask) => setAsking(ask ? p.id : null)} onRemove={() => remove(p.id)} />
          ))}
        </div>
      )}
      {adding && view && <AddPhone os={view.os} />}
    </>
  );
}
