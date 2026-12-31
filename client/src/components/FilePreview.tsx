import { useEffect, useState } from "react";
import { baseName } from "../logic/files";
import { type FileView, loadFileView, openOnDesktop } from "../store/actions";
import { set, useStore } from "../store/store";
import { Lightbox } from "./Images";
import { Md } from "./Md";
import { Btn, Modal } from "./Primitives";
import { t } from "../lang";

function PreviewModal({ topic, path, preview, onClose }: { topic: number; path: string; preview: FileView; onClose: () => void }) {
  useEffect(() => {
    const url = preview.url;
    return () => {
      if (url) URL.revokeObjectURL(url);
    };
  }, [preview.url]);
  return (
    <Modal id="fprev" className="wide" onClose={onClose}>
      <div className="mbox wide">
        <div className="fph">
          <b title={path}>{baseName(path)}</b>
          <Btn small data-act="open-desktop" onClick={() => openOnDesktop(topic, path)}>
            {t("Open on desktop")}
          </Btn>
          <Btn small variant="ghost" data-act="close-preview" onClick={onClose}>
            {t("Close")}
          </Btn>
        </div>
        <div className="fpb" id="filePreview">
          {preview.error && <p className="note">{preview.error}</p>}
          {preview.frame && <iframe title={path} sandbox="allow-scripts" src={preview.frame} />}
          {preview.md !== undefined && <Md source={preview.md} />}
          {preview.text !== undefined && <pre className="fpt">{preview.text}</pre>}
          {preview.url && <img src={preview.url} alt={baseName(path)} />}
        </div>
      </div>
    </Modal>
  );
}

function FilePreviewView({ topic, path }: { topic: number; path: string }) {
  const [preview, setPreview] = useState<FileView>({});
  const close = () => set({ filePreview: null });
  const current = useStore((s) => s.current);
  const [opened] = useState(current);

  useEffect(() => {
    if (current !== opened) close();
  }, [current, opened]);

  useEffect(() => {
    let alive = true;
    void loadFileView(topic, path).then((view) => {
      if (alive) setPreview(view);
      else if (view.url) URL.revokeObjectURL(view.url);
    });
    return () => {
      alive = false;
    };
  }, [topic, path]);

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      close();
    };
    window.addEventListener("keydown", on, true);
    return () => window.removeEventListener("keydown", on, true);
  }, []);

  return <PreviewModal topic={topic} path={path} preview={preview} onClose={close} />;
}

function FilePreview() {
  const file = useStore((s) => s.filePreview);
  if (!file) return null;
  return <FilePreviewView key={`${file.topic}:${file.path}`} topic={file.topic} path={file.path} />;
}

export function Viewers() {
  return (
    <>
      <Lightbox />
      <FilePreview />
    </>
  );
}
