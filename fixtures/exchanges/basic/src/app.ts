import { makeCard } from "./cards";

export function onSubmit(name: string, email: string, phone?: string) {
  const card = makeCard(name, email, phone);
  return card;
}
