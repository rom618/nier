import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "../api/client";
import type { FileEntry, FolderDir } from "../api/types";
import { baseName, fmtSize, newestFirst, notBackedUp, previewKind, validUploadName } from "../logic/files";
import { ageStr, minutesSince } from "../logic/format";
import { openFile, openOnDesktop } from "../store/actions";
import { useFilesStamp } from "../store/selectors";
import { Btn, LinkBtn } from "./Primitives";
import { t } from "../lang";

type Lists = Partial<Record<FolderDir, FileEntry[]>>;

function msg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function Row({ topic, e, now }: { topic: number; e: FileEntry; now: number }) {
  const previewable = previewKind(e.path) !== "other";
  return (
    <li className="fr" data-path={e.path}>
      <button className="frn" title={e.path} onClick={() => openFile(topic, e.path)}>
        {baseName(e.path)}
      </button>
      {notBackedUp(e) && (
        <span className="nbk" title={t("Not backed up")}>
          {t("not backed up")}
        </span>
      )}
      <span className="age" title={fmtSize(e.size)}>
        {ageStr(minutesSince(e.mtime, now))}
      </span>
      {previewable && (
        <LinkBtn aria-label={t("Open {name} on desktop", { name: baseName(e.path) })} data-topic={topic} onClick={() => openOnDesktop(topic, e.path)}>
          {t("Open")}
        </LinkBtn>
      )}
    </li>
  );
}

export function FilesPanel({ topic }: { topic: number }) {
  const [lists, setLists] = useState<Lists>({});
  const [drag, setDrag] = useState(false);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState<{ name: string; data: ArrayBuffer }[]>([]);
  const [note, setNote] = useState("");
  const [workOpen, setWorkOpen] = useState(false);
  const now = Date.now();
  const picker = useRef<HTMLInputElement>(null);
  const live = useRef(topic);
  live.current = topic;
  const stamp = useFilesStamp(topic);

  const load = useCallback(
    (dir: FolderDir) =>
      api
        .listFolder(topic, dir)
        .then((list) => {
          if (live.current === topic) setLists((l) => ({ ...l, [dir]: newestFirst(list) }));
        })
        .catch((e: unknown) => setNote(msg(e))),
    [topic],
  );

  useEffect(() => {
    setLists({});
    setNote("");
    setConflict([]);
    setWorkOpen(false);
  }, [topic]);

  useEffect(() => {
    void load("outputs");
    void load("in");
  }, [load, stamp]);

  useEffect(() => {
    if (workOpen) void load("work");
  }, [load, stamp, workOpen]);

  const upload = async (files: File[]) => {
    setBusy(true);
    setNote("");
    const clash: { name: string; data: ArrayBuffer }[] = [];
    for (const f of files) {
      if (!validUploadName(f.name)) {
        setNote(t("{name}: name not allowed", { name: f.name }));
        continue;
      }
      const data = await f.arrayBuffer();
      try {
        await api.uploadFile(topic, f.name, data, false);
      } catch (e) {
        if (e instanceof api.ApiError && e.status === 409) clash.push({ name: f.name, data });
        else setNote(`${f.name}: ${msg(e)}`);
      }
    }
    setConflict(clash);
    setBusy(false);
    await load("in");
  };

  const replace = async (c: { name: string; data: ArrayBuffer }) => {
    try {
      await api.uploadFile(topic, c.name, c.data, true);
      setConflict((x) => x.filter((y) => y.name !== c.name));
      await load("in");
    } catch (e) {
      setNote(`${c.name}: ${msg(e)}`);
    }
  };

  const section = (dir: FolderDir, title: string, extra?: React.ReactNode) => {
    const list = lists[dir];
    return (
      <div className="fsec" data-dir={dir}>
        <div className="fsh">
          <h3>{title}</h3>
          <span className="age">{list ? list.length : ""}</span>
        </div>
        {extra}
        <ul className="rl">
          {(list ?? []).map((e) => (
            <Row key={e.path} topic={topic} e={e} now={now} />
          ))}
        </ul>
        {list && !list.length && <div className="swg">{t("Empty")}</div>}
      </div>
    );
  };

  return (
    <div className="files" id="filesPanel">
      {section("outputs", t("Outputs##folder"))}
      {section(
        "in",
        t("In##folder"),
        <div
          className={`fdrop${drag ? " over" : ""}`}
          id="fileDrop"
          onDragOver={(e) => {
            e.preventDefault();
            setDrag(true);
          }}
          onDragLeave={() => setDrag(false)}
          onDrop={(e) => {
            e.preventDefault();
            setDrag(false);
            const files = Array.from(e.dataTransfer.files);
            if (files.length) void upload(files);
          }}
        >
          <span>{busy ? t("Uploading") : t("Drop files here")}</span>
          <Btn small data-act="pick-files" onClick={() => picker.current?.click()}>
            {t("Choose files")}
          </Btn>
          <input
            ref={picker}
            id="filePick"
            type="file"
            multiple
            hidden
            onChange={(e) => {
              const files = Array.from(e.target.files ?? []);
              e.target.value = "";
              if (files.length) void upload(files);
            }}
          />
        </div>,
      )}
      {conflict.map((c) => (
        <div className="fconf" key={c.name}>
          <span>{t("{name} exists", { name: c.name })}</span>
          <LinkBtn data-act="replace" onClick={() => void replace(c)}>
            {t("Replace")}
          </LinkBtn>
          <LinkBtn onClick={() => setConflict((x) => x.filter((y) => y.name !== c.name))}>{t("Keep")}</LinkBtn>
        </div>
      ))}
      {note && <p className="note bad">{note}</p>}
      <details
        className="fwork"
        open={workOpen}
        onToggle={(e) => setWorkOpen((e.currentTarget as HTMLDetailsElement).open)}
      >
        <summary>{t("Work##folder")}</summary>
        {workOpen && section("work", "")}
      </details>
    </div>
  );
}
