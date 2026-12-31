import * as api from "../api/client";

export const loadRules = () => api.getRules();

export const saveRule = (id: string, on: boolean) => api.setRule(id, on);

export const plugRepo = (address: string) => api.plugRulesRepo(address);

export const unplugRepo = () => api.unplugRulesRepo();
