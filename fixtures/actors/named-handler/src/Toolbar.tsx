import React from "react";
import { fileSave } from "browser-fs-access";

export function Toolbar({ drawing, notes }: { drawing: Blob; notes: Blob }) {
  const exportDrawing = () => fileSave(drawing, { fileName: "drawing.png" });
  const exportNotes = () => fileSave(notes, { fileName: "notes.txt" });
  return (
    <div>
      <button onClick={exportNotes}>Notes</button>
      <button onClick={exportDrawing}>Export</button>
    </div>
  );
}
