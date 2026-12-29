import * as api from "../api/client";

export const loadRules = async () => (await api.getRules()).rules;

export const saveRule = async (id: string, on: boolean) => (await api.setRule(id, on)).rules;
