import React from "react";
import { fileSave } from "browser-fs-access";
import type { App } from "./App";

// Größe 🙂: non-ASCII before the call site checks UTF-8 to UTF-16 positions.
type Props = { doc: string; onExport: App["onExport"] };

export function Modal({ doc, onExport }: Props) {
  return (
    <button
      onClick={() => {
        const blob = onExport(doc);
        fileSave(blob);
      }}
    >
      Export
    </button>
  );
}
