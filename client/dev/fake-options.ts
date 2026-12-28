import type { OptionIn, OptionView } from "../src/api/types";

const row = (id: string, group: string, name: string, description: string, ticked: boolean | null, applies = true, fallback = ticked !== false): OptionView => ({ id, group, name, description, default: fallback, ticked, shown: true, unavailable: null, applies });

/** The list of the Rust server, every option already seen; `applies` false is a switch that is not connected. */
const fresh = (): OptionView[] => [
  row("auto-items", "Knowledge", "Automatic items", "What a reply asks of you is added to your list", true),
  row("codex", "Engines", "Codex", "Run conversations with Codex", true),
  row("antigravity", "Engines", "Antigravity", "Run conversations with Antigravity", false),
  row("pi", "Engines", "pi", "Run conversations with pi", false),
  row("usage", "Usage", "Usage bar and Stats", "How much of your quota is used", true, false),
  row("notifications", "Comfort", "Desktop notifications", "A notice when a topic needs you or a reply stays unread", null),
  row("warming", "Comfort", "Keep conversations warm", "Keeps a paused conversation ready for up to 2 hours; uses a little quota, never when your limits are high or unknown", true),
  row("phone", "Access", "Phone access", "A read-only view of your topics from a phone", false),
];

export const fakeOptions = { list: fresh(), failRead: false, failSave: false, saved: [] as { id: string; body: OptionIn }[] };

export function resetOptions() {
  Object.assign(fakeOptions, { list: fresh(), failRead: false, failSave: false, saved: [] });
}

export function setOptions(b: { all?: Partial<OptionView>; each?: Record<string, Partial<OptionView>>; failRead?: boolean; failSave?: boolean }) {
  if (b.failRead !== undefined) fakeOptions.failRead = b.failRead;
  if (b.failSave !== undefined) fakeOptions.failSave = b.failSave;
  for (const o of fakeOptions.list) Object.assign(o, b.all, b.each?.[o.id]);
}

export function readOptions(): [number, unknown] {
  return fakeOptions.failRead ? [500, { error: "the database is busy" }] : [200, { options: fakeOptions.list }];
}

export function saveFakeOption(id: string, body: OptionIn): [number, unknown] {
  if (fakeOptions.failSave) return [500, { error: "the database is busy" }];
  const o = fakeOptions.list.find((x) => x.id === id);
  if (!o) return [404, { error: "not found" }];
  if (body.ticked && o.unavailable) return [400, { error: o.unavailable }];
  o.shown = true;
  if (body.ticked !== undefined) o.ticked = body.ticked;
  fakeOptions.saved.push({ id, body });
  return [200, { options: fakeOptions.list }];
}
