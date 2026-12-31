import { onWindows } from "./winpath";
import { type PlainKey } from "../lang";

const WINDOWS: Record<"run" | "promptRun" | "asks" | "unavailable", PlainKey> = { run: "Run as administrator", promptRun: "Run as administrator", asks: "Windows asks first", unavailable: "needs the Windows administrator window, not available yet" };
const OTHER: Record<"run" | "promptRun" | "asks" | "unavailable", PlainKey> = { run: "Run, asks your password", promptRun: "Run as root", asks: "asks your password first", unavailable: "needs the system password dialog, not available yet" };

/** The system is the server's, whatever shows the window: its topics have its paths. */
export const adminWords = (topics: { folder: string }[]) => (topics.some((t) => onWindows(t.folder)) ? WINDOWS : OTHER);
