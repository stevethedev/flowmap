import type { Opened } from "../types";

/** The use-case picker's entry for the system view (design: System view). */
export const SYSTEM_CASE = "__system__";

export type ExportFormat = "mermaid" | "svg" | "json";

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
      {project && project.cases.length > 0 && (
        <select
          value={useCase}
          disabled={busy}
          onChange={(e) => {
            onPickCase(e.target.value);
          }}
          aria-label="Use case"
        >
          {project.cases.length > 1 && <option value={SYSTEM_CASE}>System: all use cases</option>}
          {project.cases.map((c) => (
            <option key={c.id} value={c.id}>
              {c.title}
            </option>
          ))}
        </select>
      )}
      <span className="grow" />
      {canExport && (
        <select
          className="export"
          value=""
          aria-label="Export"
          onChange={(e) => {
            onExport(e.target.value as ExportFormat);
          }}
        >
          <option value="" disabled>
            Export…
          </option>
          <option value="mermaid">Mermaid (Markdown)</option>
          <option value="svg">SVG image</option>
          <option value="json">JSON</option>
        </select>
      )}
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
