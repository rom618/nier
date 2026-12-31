import { useState } from "react";
import { saveTopicInfo, setModal, toast } from "../store/actions";
import { useCurrent } from "../store/selectors";
import { Md } from "./Md";
import { Btn, Modal } from "./Primitives";
import { t } from "../lang";

export const GOAL_MAX = 300;
export const NOTES_MAX = 20 * 1024;

export function TopicInfo() {
  const cur = useCurrent();
  const topic = cur?.topic;
  const [goal, setGoal] = useState(topic?.goal ?? "");
  const [doc, setDoc] = useState(topic?.doc_page ?? "");
  const [notes, setNotes] = useState(topic?.notes ?? "");
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  if (!topic) return null;
  const tooLong = goal.length > GOAL_MAX || new TextEncoder().encode(notes).length > NOTES_MAX;
  const save = async () => {
    setBusy(true);
    setError("");
    const err = await saveTopicInfo(topic.id, { goal, doc_page: doc.trim() || null, notes });
    setBusy(false);
    if (err) {
      setError(err);
      return;
    }
    toast(t("Topic info saved"));
    setModal(null);
  };
  return (
    <Modal id="info" onClose={() => setModal(null)}>
      <div className="mbox info">
        <div className="swg">{t("Topic info, {name}", { name: topic.name })}</div>
        <div className="ibody">
          <label>
            {t("Goal")}
            <input id="infoGoal" value={goal} aria-label={t("Goal")} placeholder={t("One line: what this topic is for")} onChange={(e) => setGoal(e.target.value)} />
            <small className={goal.length > GOAL_MAX ? "bad" : ""}>
              {goal.length}/{GOAL_MAX}
            </small>
          </label>
          <label>
            {t("Docs page")}
            <input id="infoDoc" value={doc} aria-label={t("Docs page")} placeholder="repo/topics/name.md" onChange={(e) => setDoc(e.target.value)} />
          </label>
          <div className="ilabel">
            <span>{t("Notes")}</span>
            <button className="lnk" id="infoPreview" onClick={() => setPreview(!preview)}>
              {preview ? t("Edit") : t("Preview")}
            </button>
          </div>
          {preview ? <Md source={notes} /> : <textarea id="infoNotes" aria-label={t("Notes")} value={notes} placeholder={t("Markdown notes")} onChange={(e) => setNotes(e.target.value)} />}
          {error && <p className="note bad">{error}</p>}
        </div>
        <div className="acts iacts">
          <Btn small variant="ghost" onClick={() => setModal(null)}>
            {t("Cancel")}
          </Btn>
          <Btn small variant="primary" id="infoSave" disabled={tooLong} loading={busy} onClick={() => void save()}>
            {t("Save")}
          </Btn>
        </div>
      </div>
    </Modal>
  );
}
