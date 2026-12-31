import { type RefObject, useLayoutEffect, useRef } from "react";
import { toast, uploadAttachments } from "../store/actions";
import { currentTopicId } from "../store/selectors";
import { getState } from "../store/store";
import { IconAttach } from "./Icon";
import { ImageStrip } from "./Images";
import { currentAreas, MdInline } from "./Md";
import { imagePaths } from "../logic/images";
import { filePaths } from "../logic/markdown";
import { fitHeight } from "../logic/autosize";
import { clipboardImages, insertAt, mentionText } from "../logic/attach";
import { t } from "../lang";

export function FormFiles({ text, links = false }: { text: string; links?: boolean }) {
  const areas = currentAreas();
  const images = imagePaths(text, areas);
  const files = links ? filePaths(text, areas).filter((p) => !images.includes(p)) : [];
  if (!images.length && !files.length) return null;
  return (
    <div className="pfiles">
      <ImageStrip topic={currentTopicId(getState())} paths={images} />
      {files.map((p) => (
        <MdInline key={p} source={p} />
      ))}
    </div>
  );
}

export function FormField({
  onText,
  value,
  className,
  label,
  placeholder,
  inputRef,
}: {
  onText: (text: string) => void;
  value: string;
  className: string;
  label: string;
  placeholder: string;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
}) {
  const own = useRef<HTMLTextAreaElement>(null);
  const box = inputRef ?? own;
  const fileIn = useRef<HTMLInputElement>(null);
  const attach = async (files: File[]) => {
    const topic = currentTopicId(getState());
    if (topic === null || !files.length) return;
    const pos = box.current?.selectionStart ?? value.length;
    const saved = await uploadAttachments(topic, files);
    if (!saved.length) return;
    const now = box.current?.value ?? value;
    const next = insertAt(now, Math.min(pos, now.length), mentionText(saved));
    onText(next.value);
    setTimeout(() => {
      box.current?.focus();
      box.current?.setSelectionRange(next.caret, next.caret);
    }, 0);
  };
  useLayoutEffect(() => {
    if (box.current) fitHeight(box.current, value || placeholder, 200);
  }, [value, placeholder, box]);
  return (
    <>
    <div className="pfrow">
      <textarea
        ref={box}
        rows={1}
        className={className}
        placeholder={placeholder}
        aria-label={label}
        value={value}
        onChange={(e) => onText(e.target.value)}
        onPaste={(e) => {
          const files = Array.from(e.clipboardData.files);
          if (files.length) {
            e.preventDefault();
            void attach(files);
            return;
          }
          if (e.clipboardData.types.includes("text/plain")) return;
          e.preventDefault();
          navigator.clipboard
            .read()
            .then(clipboardImages)
            .then(attach, (err: unknown) => toast(t("Paste: {error}", { error: err instanceof Error ? err.message : t("clipboard not readable") })));
        }}
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes("Files")) e.preventDefault();
        }}
        onDrop={(e) => {
          const files = Array.from(e.dataTransfer.files);
          if (!files.length) return;
          e.preventDefault();
          void attach(files);
        }}
      />
      <button type="button" className="attachb pfat" aria-label={t("Attach files to the form")} title={t("Add files (or paste, or drop them on the box)")} onClick={() => fileIn.current?.click()}>
        <IconAttach />
      </button>
      <input
        ref={fileIn}
        type="file"
        multiple
        hidden
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          void attach(files);
        }}
      />
    </div>
    <FormFiles text={value} links />
    </>
  );
}
