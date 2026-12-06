import { save } from "./store";

export async function onSave(draft: string) {
  const confirmation = await save(draft, { tag: "note" });
  return confirmation;
}
