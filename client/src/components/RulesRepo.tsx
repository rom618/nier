import { type FormEvent, useState } from "react";
import type { RepoView, ToldRule } from "../api/types";
import { repoLine } from "../logic/rules";
import { Btn } from "./Primitives";
import { known, t } from "../lang";

interface Props {
  repo: RepoView | null;
  rules: ToldRule[];
  editable: boolean;
  onPlug: (address: string) => Promise<void>;
  onUnplug: () => Promise<void>;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function useRepoActions(onDone: () => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      onDone();
    } catch (e) {
      setError(message(e));
    }
    setBusy(false);
  };
  return { busy, error, run, clear: () => setError(null) };
}

/** The one repository plugged into Nier: where it comes from and when it was read. */
export function RepoCard({ repo, rules, editable, onPlug, onUnplug }: Props) {
  const [changing, setChanging] = useState(false);
  const [address, setAddress] = useState("");
  const { busy, error, run, clear } = useRepoActions(() => setChanging(false));
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void run(() => onPlug(address));
  };
  const change = () => {
    setAddress(repo?.address ?? "");
    clear();
    setChanging(true);
  };
  const failed = error && (
    <span className="bad" role="alert">
      {error}
    </span>
  );
  if (!repo || changing)
    return (
      <form className="rcard" id="repoCard" onSubmit={submit}>
        <div className="setl">
          <b>{repo ? t("Change the rules repository") : t("No rules repository yet")}</b>
          <span>{t("Nier only reads it. Its changes apply by themselves.")}</span>
          {failed}
        </div>
        {editable && (
          <div className="rplug">
            <input type="text" id="repoAddress" aria-label={t("Git address or folder")} placeholder={t("Git address or folder")} value={address} onChange={(e) => setAddress(e.target.value)} />
            <Btn variant="primary" type="submit" id="repoPlug" loading={busy} disabled={!address.trim()}>
              {t("Plug in")}
            </Btn>
            {changing && (
              <Btn variant="ghost" onClick={() => setChanging(false)}>
                {t("Cancel")}
              </Btn>
            )}
          </div>
        )}
      </form>
    );
  return (
    <div className="rcard" id="repoCard">
      <div className="setl">
        <b title={repo.address}>{repo.name || repo.address}</b>
        <span>{repoLine(repo, rules)}</span>
        {repo.error && <span className="bad">{t("Could not read it: {error}", { error: known(repo.error) })}</span>}
        {failed}
      </div>
      {editable && !repo.set_by_config && (
        <div className="racts">
          <Btn small id="repoChange" onClick={change}>
            {t("Change##button")}
          </Btn>
          <Btn small variant="ghost" id="repoUnplug" loading={busy} onClick={() => void run(onUnplug)}>
            {t("Unplug")}
          </Btn>
        </div>
      )}
    </div>
  );
}
