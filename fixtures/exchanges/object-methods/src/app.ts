import { api } from "./api";

export function onLoad(id: string) {
  const record = api.load(id);
  return api.describe(record);
}
