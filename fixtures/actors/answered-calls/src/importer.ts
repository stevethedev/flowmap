import { fileOpen } from "browser-fs-access";
import { upload } from "./api";

export async function onImport() {
  const file = await fileOpen({ extensions: [".csv"] });
  const text = await file.text();
  return upload(text);
}
