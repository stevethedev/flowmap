import { useEffect, useRef, useState } from "react";
import type { Opened } from "../types";
import { ExportMenu, type ExportFormat } from "./ExportMenu";

/** The use-case picker's entry for the system view (design: System view). */
export const SYSTEM_CASE = "__system__";

/** How long the arrows must rest on a use case before it runs. */
const SETTLE_MS = 700;

/** Keys that move a closed `<select>` to another option, which fires a change on Windows and Linux. */
const MOVES = new Set(["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"]);

/**
 * The use cases, one of them on screen. A pick with the pointer runs at once; moving with the
 * arrow keys runs only the use case they stop on (Enter, leaving the picker, or a pause), since
 * each run is a whole analysis.
 */
function UseCasePicker({
  project,
  useCase,
  busy,
  onPick,
}: {
  project: Opened;
  useCase: string;
  busy: boolean;
  onPick: (id: string) => void;
}): React.JSX.Element {
  const [pending, setPending] = useState<string | null>(null);
  const byKeys = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(
    () => (): void => {
      window.clearTimeout(timer.current);
    },
    [],
  );
  const commit = (id: string | null): void => {
    window.clearTimeout(timer.current);
    byKeys.current = false;
    setPending(null);
    if (id !== null && id !== useCase) onPick(id);
  };
  return (
    <select
      value={pending ?? useCase}
      disabled={busy}
      aria-label="Use case"
      onKeyDown={(e) => {
        if (MOVES.has(e.key) || e.key.length === 1) byKeys.current = true;
        if (e.key === "Enter") commit(pending);
      }}
      onChange={(e) => {
        const id = e.target.value;
        if (!byKeys.current) {
          commit(id);
          return;
        }
        setPending(id);
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => {
          commit(id);
        }, SETTLE_MS);
      }}
      onBlur={() => {
        commit(pending);
      }}
    >
      {project.cases.length > 1 && <option value={SYSTEM_CASE}>System: all use cases</option>}
      {project.cases.map((c) => (
        <option key={c.id} value={c.id}>
          {c.title}
        </option>
      ))}
    </select>
  );
}

/** The project, its use cases, and what can be done with them. */
export function TopBar({
  project,
  useCase,
  busy,
  canExport,
  onPickCase,
  onExport,
  onFindUseCases,
  onOpenFolder,
}: {
  project: Opened | null;
  useCase: string;
  busy: boolean;
  canExport: boolean;
  onPickCase: (id: string) => void;
  onExport: (format: ExportFormat) => void;
  onFindUseCases: () => void;
  onOpenFolder: () => void;
}): React.JSX.Element {
  return (
    <header className="top">
      <h1>Flowmap</h1>
      <span className="meta">{project ? project.name : "No folder open"}</span>
      {project && project.cases.length > 0 && <UseCasePicker project={project} useCase={useCase} busy={busy} onPick={onPickCase} />}
      <span className="grow" />
      {canExport && <ExportMenu onExport={onExport} />}
      {project && (
        <button className="act ghost" disabled={busy} onClick={onFindUseCases}>
          Find use cases
        </button>
      )}
      <button className="act" disabled={busy} onClick={onOpenFolder}>
        Open folder…
      </button>
    </header>
  );
}
