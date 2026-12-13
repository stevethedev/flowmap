import { useEffect, useRef, useState } from "react";
import type { Comparing } from "../hooks/useComparison";
import type { BoxKind, Hit, Opened } from "../types";
import { ExportMenu, type ExportFormat } from "./ExportMenu";
import { Icon } from "./Icon";
import { Mark } from "./Mark";
import { Menu } from "./Menu";
import { SearchBox } from "./SearchBox";

/** How the view on screen is shown. */
export type Mode = "diagram" | "outline";

/** The longest commit title the Compare picker shows whole. */
const TITLE_MAX = 48;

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
      title={project.name}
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

type More = "open" | "find" | "update" | "auto-update";

/** Looking for a newer Flowmap from the More menu: the running version, and the automatic checks. */
export interface UpdateItems {
  readonly version: string;
  readonly autoCheck: boolean;
  readonly onCheck: () => void;
  readonly onAutoCheck: (on: boolean) => void;
}

/** Open folder, Find use cases, and updates: seldom needed once a project is open. */
function MoreMenu({
  busy,
  canFind,
  updates,
  onPick,
}: {
  busy: boolean;
  canFind: boolean;
  updates: UpdateItems | null;
  onPick: (item: More) => void;
}): React.JSX.Element {
  const items: (readonly [More, string])[] = [["open", "Open folder…"]];
  if (canFind) items.push(["find", "Find use cases"]);
  if (updates) {
    items.push(["update", `Check for updates (you have ${updates.version})`]);
    items.push(["auto-update", updates.autoCheck ? "Stop checking for updates by itself" : "Check for updates by itself"]);
  }
  return <Menu label={<Icon name="more" />} name="More" menuLabel="More" items={items} disabled={busy} onPick={onPick} />;
}

/** Comparing with an earlier commit: a compact picker, named for screen readers. */
function ComparePicker({ comparing }: { comparing: Comparing }): React.JSX.Element {
  return (
    <select
      className="since-pick"
      aria-label="Compare with"
      title="Compare with an earlier commit"
      value={comparing.sinceId}
      onChange={(e) => {
        comparing.setSinceId(e.target.value);
      }}
    >
      <option value="">Compare…</option>
      {comparing.commits.map((c, i) => (
        <option key={c.id} value={c.id}>
          {c.short} {i === 0 ? "(checked out) " : ""}
          {c.title.length > TITLE_MAX ? `${c.title.slice(0, TITLE_MAX - 1)}…` : c.title}
        </option>
      ))}
    </select>
  );
}

/** The one toolbar: the project and its use case, search, how the view is shown, and what can be done with it. */
export function TopBar({
  project,
  useCase,
  busy,
  onPickCase,
  search,
  mode,
  onMode,
  comparing,
  diagnostics,
  onDiagnostics,
  sideShown,
  onSide,
  canExport,
  onExport,
  onFindUseCases,
  onOpenFolder,
  updates = null,
}: {
  project: Opened | null;
  useCase: string;
  busy: boolean;
  onPickCase: (id: string) => void;
  /** Search, when there is a view to search. */
  search: { find: (q: string) => Promise<Hit[]>; kindOf: (box: string) => BoxKind; onJump: (h: Hit) => void } | null;
  /** The view's mode, when there is a view. */
  mode: Mode | null;
  onMode: (m: Mode) => void;
  /** Comparing with a commit, when the view can be compared. */
  comparing: Comparing | null;
  /** Whether the Diagnostics panel is shown and how many gaps the view has, when there are diagnostics. */
  diagnostics: { shown: boolean; gaps: number } | null;
  onDiagnostics: () => void;
  /** Whether the side panel is shown. */
  sideShown: boolean;
  onSide: () => void;
  canExport: boolean;
  onExport: (format: ExportFormat) => void;
  onFindUseCases: () => void;
  onOpenFolder: () => void;
  /** The update items, once the running version is known. */
  updates?: UpdateItems | null;
}): React.JSX.Element {
  const gaps = diagnostics?.gaps ?? 0;
  return (
    <header className="toolbar">
      <div className="toolbar-start">
        <Mark size={18} className="toolbar-mark" />
        <h1>Flowmap</h1>
        <span className="meta">{project ? project.name : "No folder open"}</span>
        {project && project.cases.length > 0 && (
          <>
            <span className="sep" aria-hidden="true">
              ›
            </span>
            <UseCasePicker project={project} useCase={useCase} busy={busy} onPick={onPickCase} />
          </>
        )}
      </div>
      <div className="toolbar-mid">{search && <SearchBox find={search.find} kindOf={search.kindOf} onJump={search.onJump} />}</div>
      <div className="toolbar-end">
        {mode && (
          <span className="modes" role="group" aria-label="Show as">
            <button
              className="act ghost small"
              aria-pressed={mode === "diagram"}
              onClick={() => {
                onMode("diagram");
              }}
            >
              Diagram
            </button>
            <button
              className="act ghost small"
              aria-pressed={mode === "outline"}
              onClick={() => {
                onMode("outline");
              }}
            >
              Outline
            </button>
          </span>
        )}
        {comparing && comparing.commits.length > 0 && <ComparePicker comparing={comparing} />}
        {diagnostics && (
          <button
            className="act ghost icon-button"
            aria-pressed={diagnostics.shown}
            aria-label={gaps > 0 ? `Diagnostics, ${String(gaps)} ${gaps === 1 ? "gap" : "gaps"}` : "Diagnostics"}
            title="Diagnostics"
            onClick={onDiagnostics}
          >
            <Icon name="diagnostics" />
            {gaps > 0 && (
              <span className="count" aria-hidden="true">
                {gaps > 99 ? "99+" : gaps}
              </span>
            )}
          </button>
        )}
        {canExport && <ExportMenu onExport={onExport} />}
        <MoreMenu
          busy={busy}
          canFind={project !== null}
          updates={updates}
          onPick={(item) => {
            if (item === "open") onOpenFolder();
            else if (item === "find") onFindUseCases();
            else if (item === "update") updates?.onCheck();
            else updates?.onAutoCheck(!updates.autoCheck);
          }}
        />
        <button className="act ghost icon-button" aria-pressed={sideShown} aria-label="Side panel" title="Side panel" onClick={onSide}>
          <Icon name="panel" />
        </button>
      </div>
    </header>
  );
}
