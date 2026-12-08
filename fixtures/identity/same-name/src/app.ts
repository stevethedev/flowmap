import { open, save } from "./files";

export function onSave(text: string) {
  const handle = open();
  return save(text, handle);
}
