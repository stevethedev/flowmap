import { remember } from "./cache/memo";
import { save } from "./data/store";
import { read } from "./ui/form";

export async function onSave(draft: string) {
  const title = read(draft);
  const receipt = await save(title);
  const seen = remember(receipt.id);
  return { receipt, seen };
}
