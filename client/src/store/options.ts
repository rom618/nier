import * as api from "../api/client";
import type { OptionIn, OptionsView } from "../api/types";
import { typingActive } from "../logic/formHold";
import { NOTIFICATIONS, hasUnseen, optionRows, worthAsking } from "../logic/options";
import { setModal } from "./slices/nav";
import { setPref } from "./slices/settings";
import { loadEngines, loadUsage } from "./slices/stream";
import { getState } from "./store";

let offered = false;
let byItself = false;

export const openedByItself = () => byItself;

export function closeOptions() {
  byItself = false;
  setModal(null);
}

export const desktopApp = () => api.isDesktop();

export const loadOptions = (): Promise<OptionsView> => api.getOptions();

/** Opens the form once, when this computer's person has not seen every option. */
export async function offerOptions() {
  if (offered || getState().readOnly || getState().phone) return;
  const view = await loadOptions();
  if (offered) return;
  offered = true;
  const rows = optionRows(view.options, { desktop: desktopApp(), notify: getState().prefs.notify });
  if (hasUnseen(view.options) && worthAsking(rows)) openWhenQuiet();
}

function openWhenQuiet() {
  if (getState().modal === "options") return;
  if (Object.values(getState().typedAt).some((at) => typingActive(at, Date.now()))) return void setTimeout(openWhenQuiet, 1000);
  if (getState().modal !== null) return;
  byItself = true;
  setModal("options");
}

export async function saveOptions(saves: { id: string; body: OptionIn }[]) {
  for (const { id, body } of saves) {
    await api.saveOption(id, body);
    if (id === NOTIFICATIONS && typeof body.ticked === "boolean") setPref("notify", body.ticked);
  }
  if (saves.some((s) => s.body.ticked !== undefined)) await Promise.all([loadUsage().catch(() => undefined), loadEngines()]);
}
