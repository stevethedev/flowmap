import { fileSave } from "browser-fs-access";

const scene = { doc: "" };

export function setDoc(doc: string) {
  scene.doc = doc;
}

export async function onExportPng() {
  await exportAs("png", scene.doc);
}

async function exportAs(type: "png" | "svg", doc: string) {
  if (type === "svg") {
    const svg = toSvg(doc);
    await fileSave(svg, { fileName: "doc.svg" });
  } else {
    const png = toPng(doc);
    await fileSave(png, { fileName: "doc.png" });
  }
}

function toSvg(doc: string): Blob {
  return new Blob([doc], { type: "image/svg+xml" });
}

function toPng(doc: string): Blob {
  return new Blob([doc], { type: "image/png" });
}
