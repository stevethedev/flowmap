import React from "react";
import { fileSave } from "browser-fs-access";

export function ExportButton({ drawing }: { drawing: Blob }) {
  return (
    <button onClick={() => fileSave(drawing, { fileName: "drawing.png" })}>Export</button>
  );
}
