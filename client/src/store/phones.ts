import * as api from "../api/client";
import type { PairView, PhonesView } from "../api/types";
import { type Refusal, refusal } from "../logic/phones";

/** Null when this view may not manage phones: the server keeps that to the computer's own key. */
export async function loadPhones(): Promise<PhonesView | null> {
  try {
    return await api.listPhones();
  } catch (e) {
    if (e instanceof api.ApiError && e.status === 403) return null;
    throw e;
  }
}

export const removePhone = (id: number) => api.removePhone(id);

/** Null when phone access is off. A new code cancels the one before. */
export async function pairPhone(): Promise<PairView | null> {
  try {
    return await api.pairPhone();
  } catch (e) {
    if (e instanceof api.ApiError && e.status === 404) return null;
    throw e;
  }
}

/** Null when the phone is connected, else why not. */
export async function connectPhone(code: string, name: string): Promise<Refusal | null> {
  try {
    await api.connectPhone(code, name);
    return null;
  } catch (e) {
    return e instanceof api.ApiError ? refusal(e.status, e.message) : refusal(null, "");
  }
}
