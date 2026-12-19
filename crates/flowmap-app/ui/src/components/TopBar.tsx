import { useEffect, useRef, useState } from "react";
import type { Comparing } from "../hooks/useComparison";
import type { BoxKind, Commit, Hit, Opened } from "../types";
import { useNarrow } from "../hooks/useNarrow";
import { isSearchKey } from "../model/keys";
import { ExportMenu, FORMATS, type ExportFormat } from "./ExportMenu";
import { Icon } from "./Icon";
import { Mark } from "./Mark";
import { Menu } from "./Menu";
import { SearchBox, type SearchEnd } from "./SearchBox";

/** How the view on screen is shown. */
export type Mode = "diagram" | "outline";

/** The longest commit title the Compare picker shows whole. */
const TITLE_MAX = 48;

/** The use-case picker's entry for the system view (design: System view). */
export const SYSTEM_CASE = "__system__";

/** No use case needs attention. */
const NONE: ReadonlySet<string> = new Set();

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
  broken,
  onPick,
}: {
  project: Opened;
  useCase: string;
  busy: boolean;
  /** Use cases that no longer find their code, marked as such. */
  broken: ReadonlySet<string>;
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
          {broken.has(c.id) ? `${c.title} (needs attention)` : c.title}
        </option>
      ))}
    </select>
  );
}

/** What the project menu does. */
type ProjectItem = "open" | "find" | "catalog";

/** The project's name, opening a menu to open another folder, find use cases in this one, or see its catalog. */
function ProjectMenu({
  project,
  busy,
  onOpenFolder,
  onFindUseCases,
  onCatalog,
}: {
  project: Opened;
  busy: boolean;
  onOpenFolder: () => void;
  onFindUseCases: () => void;
  onCatalog: () => void;
}): React.JSX.Element {
  const items: readonly (readonly [ProjectItem, string])[] = [
    ["open", "Open folder…"],
    ["find", "Find use cases"],
    ["catalog", "Catalog"],
  ];
  const label = (
    <>
      <Icon name="folder" />
      <span className="project-name">{project.name}</span>
      <Icon name="chevron" />
    </>
  );
  return (
    <Menu
      className="project-menu"
      label={label}
      name={`Project: ${project.name}`}
      menuLabel="Project"
      items={items}
      disabled={busy}
      onPick={(item) => {
        if (item === "open") onOpenFolder();
        else if (item === "find") onFindUseCases();
        else onCatalog();
      }}
    />
  );
}

type More = "update" | "auto-update" | ExportFormat;

/** Looking for a newer Flowmap from the More menu: the running version, and the automatic checks. */
export interface UpdateItems {
  readonly version: string;
  readonly autoCheck: boolean;
  readonly onCheck: () => void;
  readonly onAutoCheck: (on: boolean) => void;
}

/** What the More menu holds: the update items, and in a narrow window the export formats. */
function moreItems(updates: UpdateItems | null, exports: boolean): (readonly [More, string])[] {
  const items: (readonly [More, string])[] = exports ? FORMATS.map(([f, text]) => [f, `Export as ${text}`] as const) : [];
  if (updates) {
    items.push(["update", `Check for updates (you have ${updates.version})`]);
    items.push(["auto-update", updates.autoCheck ? "Stop checking for updates by itself" : "Check for updates by itself"]);
  }
  return items;
}

/** A commit as the Compare picker lists it; the one compared with reads as the chip does. */
function commitLabel(c: Commit, newest: boolean, chosen: boolean): string {
  if (chosen) return `Since ${c.short}`;
  const title = c.title.length > TITLE_MAX ? `${c.title.slice(0, TITLE_MAX - 1)}…` : c.title;
  return `${c.short} ${newest ? "(checked out) " : ""}${title}`;
}

/** Comparing with an earlier commit: a compact picker, named for screen readers, and a way back once one is chosen. */
function ComparePicker({ comparing }: { comparing: Comparing }): React.JSX.Element {
  const on = comparing.sinceId !== "";
  return (
    <span className={on ? "compare is-on" : "compare"}>
      <Icon name="when" />
      <select
        className="compare-pick"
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
            {commitLabel(c, i === 0, c.id === comparing.sinceId)}
          </option>
        ))}
      </select>
      {on && (
        <button
          className="compare-clear"
          aria-label="Stop comparing"
          title="Stop comparing"
          onClick={() => {
            comparing.setSinceId("");
          }}
        >
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}

/** Diagram or Outline: two segments, or in a narrow window one button that switches to the other. */
function Modes({ mode, narrow, onMode }: { mode: Mode; narrow: boolean; onMode: (m: Mode) => void }): React.JSX.Element {
  if (narrow) {
    const other: Mode = mode === "diagram" ? "outline" : "diagram";
    return (
      <button
        className="act ghost icon-button"
        aria-label={`Show as ${other}`}
        title={`Show as ${other}`}
        onClick={() => {
          onMode(other);
        }}
      >
        <Icon name={other} />
      </button>
    );
  }
  return (
    <span className="modes" role="group" aria-label="Show as">
      {(["diagram", "outline"] as const).map((m) => (
        <button
          key={m}
          className="act ghost small"
          aria-pressed={mode === m}
          onClick={() => {
            onMode(m);
          }}
        >
          {m === "diagram" ? "Diagram" : "Outline"}
        </button>
      ))}
    </span>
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
  onCatalog,
  onOpenFolder,
  onUseCase = null,
  health = null,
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
  /** Shows the project's catalog entries. */
  onCatalog: () => void;
  onOpenFolder: () => void;
  /** Opens rename and remove for the use case on screen. */
  onUseCase?: (() => void) | null;
  /** The use cases that need attention, and what to say about them, when any do (design: Teaching Flowmap, Upkeep). */
  health?: { broken: ReadonlySet<string>; label: string; onOpen: () => void } | null;
  /** The update items, once the running version is known. */
  updates?: UpdateItems | null;
}): React.JSX.Element {
  const gaps = diagnostics?.gaps ?? 0;
  const narrow = useNarrow();
  const [searching, setSearching] = useState(false);
  // The search button, and whether it takes the focus back when it returns: after a dismissal, or when the
  // focus was still in the search bar (on its close button), not after a move elsewhere.
  const searchButton = useRef<HTMLButtonElement>(null);
  const refocus = useRef(false);
  // The bar search opens over the toolbar: what it holds goes away when search closes.
  const searchBar = useRef<HTMLElement>(null);
  const closeSearch = (how: SearchEnd): void => {
    refocus.current = how === "dismissed" || searchBar.current?.contains(document.activeElement) === true;
    setSearching(false);
  };
  useEffect(() => {
    if (searching || !refocus.current) return;
    refocus.current = false;
    searchButton.current?.focus();
  }, [searching]);
  // In a narrow window search is a button; its keys open the field over the toolbar.
  const folded = narrow && search !== null;
  // A wider window shows the field in the toolbar again: the open search is over.
  useEffect(() => {
    if (!folded) setSearching(false);
  }, [folded]);
  useEffect(() => {
    if (!folded || searching) return;
    const onKey = (e: KeyboardEvent): void => {
      if (!isSearchKey(e)) return;
      e.preventDefault();
      setSearching(true);
    };
    window.addEventListener("keydown", onKey);
    return (): void => {
      window.removeEventListener("keydown", onKey);
    };
  }, [folded, searching]);
  if (folded && searching) {
    return (
      <header className="toolbar is-searching" ref={searchBar}>
        <SearchBox find={search.find} kindOf={search.kindOf} onJump={search.onJump} autoFocus onDone={closeSearch} />
        <button
          className="act ghost icon-button"
          aria-label="Close search"
          title="Close search"
          onClick={() => {
            closeSearch("dismissed");
          }}
        >
          <Icon name="close" />
        </button>
      </header>
    );
  }
  const more = moreItems(updates, narrow && canExport);
  return (
    <header className="toolbar">
      <div className="toolbar-start">
        <Mark size={18} className="toolbar-mark" />
        <h1 className="sr-only">Flowmap</h1>
        {project ? (
          <ProjectMenu project={project} busy={busy} onOpenFolder={onOpenFolder} onFindUseCases={onFindUseCases} onCatalog={onCatalog} />
        ) : (
          <button className="act ghost" disabled={busy} onClick={onOpenFolder}>
            Open folder…
          </button>
        )}
        {project && project.cases.length > 0 && (
          <>
            <span className="sep" aria-hidden="true">
              /
            </span>
            <span className="pick">
              <UseCasePicker project={project} useCase={useCase} busy={busy} broken={health?.broken ?? NONE} onPick={onPickCase} />
              <Icon name="chevron" />
            </span>
            {onUseCase && useCase !== SYSTEM_CASE && useCase !== "" && (
              <button
                className="act ghost icon-button"
                aria-label="Rename or remove this use case"
                title="Rename or remove"
                disabled={busy}
                onClick={onUseCase}
              >
                <Icon name="more" />
              </button>
            )}
            {health && (
              <button className="act ghost attention" aria-label={health.label} title={health.label} onClick={health.onOpen}>
                <Icon name="attention" />
                <span className="act-words">{health.label}</span>
              </button>
            )}
          </>
        )}
      </div>
      <div className="toolbar-mid">
        {search && !narrow && <SearchBox find={search.find} kindOf={search.kindOf} onJump={search.onJump} />}
      </div>
      <div className="toolbar-end">
        {folded && (
          <button
            ref={searchButton}
            className="act ghost icon-button"
            aria-label="Find a function or datum"
            title="Find a function or datum"
            onClick={() => {
              setSearching(true);
            }}
          >
            <Icon name="search" />
          </button>
        )}
        {mode && <Modes mode={mode} narrow={narrow} onMode={onMode} />}
        {comparing && comparing.commits.length > 0 && <ComparePicker comparing={comparing} />}
        <span className="toolbar-divider" aria-hidden="true" />
        {diagnostics && (
          <button
            className="act ghost diag-button"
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
        {canExport && !narrow && <ExportMenu onExport={onExport} />}
        {more.length > 0 && (
          <Menu
            label={<Icon name="more" />}
            name="More"
            menuLabel="More"
            items={more}
            onPick={(item) => {
              if (item === "update") updates?.onCheck();
              else if (item === "auto-update") updates?.onAutoCheck(!updates.autoCheck);
              else onExport(item);
            }}
          />
        )}
        <button className="act ghost icon-button" aria-pressed={sideShown} aria-label="Side panel" title="Side panel" onClick={onSide}>
          <Icon name="panel" />
        </button>
      </div>
    </header>
  );
}
