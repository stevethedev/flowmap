import React from "react";
import { fileSave } from "browser-fs-access";

export function Child({ drawing }: { drawing: Blob }) {
  const exportDrawing = () => fileSave(drawing, { fileName: "drawing.png" });
  return <button onClick={exportDrawing}>Export</button>;
}
