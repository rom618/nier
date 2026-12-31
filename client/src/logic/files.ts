import type { FileEntry } from "../api/types";
import { t } from "../lang";
import { num } from "./format";

export type PreviewKind = "html" | "md" | "image" | "text" | "other";

const IMAGES = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const TEXT = ["txt", "log", "json", "yaml", "yml", "toml", "csv", "sh", "rs", "ts", "py"];

export function extOf(path: string): string {
  const name = baseName(path);
  const i = name.lastIndexOf(".");
  return i <= 0 ? "" : name.slice(i + 1).toLowerCase();
}

export function baseName(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? path : path.slice(i + 1);
}

export function previewKind(path: string): PreviewKind {
  const e = extOf(path);
  if (e === "html" || e === "htm") return "html";
  if (e === "md" || e === "markdown") return "md";
  if (IMAGES.includes(e)) return "image";
  if (TEXT.includes(e)) return "text";
  return "other";
}

export function imageType(path: string): string {
  const e = extOf(path);
  return e === "svg" ? "image/svg+xml" : e === "jpg" ? "image/jpeg" : `image/${e}`;
}

export function newestFirst(list: FileEntry[]): FileEntry[] {
  return list.slice().sort((a, b) => b.mtime - a.mtime || a.path.localeCompare(b.path));
}

export function notBackedUp(e: FileEntry): boolean {
  return e.backed_up === false;
}

export function fmtSize(n: number): string {
  if (n < 1024) return t("{n} B", { n });
  if (n < 1024 * 1024) return t("{n} KB", { n: num(n / 1024, n < 10240 ? 1 : 0) });
  return t("{n} MB", { n: num(n / 1024 / 1024, 1) });
}

export function validUploadName(name: string): boolean {
  return name.length > 0 && name.length <= 200 && !name.includes("/") && !name.startsWith(".");
}

export function rawPath(topic: number, path: string): string {
  return `/api/topics/${topic}/folder/raw?path=${encodeURIComponent(path)}`;
}

export function uploadPath(topic: number, name: string, replace: boolean): string {
  return `/api/topics/${topic}/folder/in/${encodeURIComponent(name)}?replace=${replace}`;
}
