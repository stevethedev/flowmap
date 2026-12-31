import { write } from "./disk";

export async function save(title: string) {
  const receipt = await write(title);
  return receipt;
}
