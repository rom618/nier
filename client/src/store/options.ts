import * as api from "../api/client";
import type { OptionIn, OptionsView } from "../api/types";
import { NOTIFICATIONS, hasUnseen } from "../logic/options";
import { setModal } from "./slices/nav";
import { setPref } from "./slices/settings";
import { getState } from "./store";

let offered = false;

export const desktopApp = () => api.isDesktop();

export const loadOptions = (): Promise<OptionsView> => api.getOptions();

/** Opens the form once, when this computer's person has not seen every option. */
export async function offerOptions() {
  if (offered || getState().readOnly) return;
  const view = await loadOptions();
  if (offered) return;
  offered = true;
  if (hasUnseen(view.options) && getState().modal === null) setModal("options");
}

export async function saveOptions(saves: { id: string; body: OptionIn }[]) {
  for (const { id, body } of saves) {
    await api.saveOption(id, body);
    if (id === NOTIFICATIONS && typeof body.ticked === "boolean") setPref("notify", body.ticked);
  }
}
