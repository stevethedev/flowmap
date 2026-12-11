import type { Comparing } from "../hooks/useComparison";
import type { BoxKind, Hit, VisibleBox } from "../types";
import { SearchBox } from "./SearchBox";

/** How the view on screen is shown. */
export type Mode = "diagram" | "outline";

/** What the window last said: news, or that something failed. */
export interface Status {
  readonly text: string;
  readonly tone: "info" | "error";
}

/** The longest commit title the Compare picker shows whole. */
const TITLE_MAX = 48;

/** Where the selection is, finding, comparing, and how the view is shown. */
export function ViewBar({
  path,
  onCrumb,
  search,
  comparing,
  status,
  stale,
  onStale,
  mode,
  onMode,
  diagnostics,
  onDiagnostics,
}: {
  /** The selected box and its containers, outermost first. */
  path: readonly VisibleBox[];
  onCrumb: (id: string) => void;
  /** Search, when there is a view to search. */
  search: { find: (q: string) => Promise<Hit[]>; kindOf: (box: string) => BoxKind; onJump: (h: Hit) => void } | null;
  /** Comparing with a commit, when the view can be compared. */
  comparing: Comparing | null;
  status: Status;
  /** Why the diagram may be out of date, if it may. */
  stale: string | null;
  onStale: () => void;
  /** The view's mode, when there is a view. */
  mode: Mode | null;
  onMode: (m: Mode) => void;
  /** Whether the Diagnostics panel is shown, when there are diagnostics. */
  diagnostics: boolean | null;
  onDiagnostics: () => void;
}): React.JSX.Element {
  return (
    <nav className="bar2">
      <div className="crumbs">
        {path.map((b, i) => (
          <span key={b.id}>
            {i > 0 && <b> › </b>}
            <button
              onClick={() => {
                onCrumb(b.id);
              }}
            >
              {b.label}
            </button>
          </span>
        ))}
      </div>
      {search && <SearchBox find={search.find} kindOf={search.kindOf} onJump={search.onJump} />}
      {comparing && comparing.commits.length > 0 && (
        <label className="since-pick">
          <span>Compare with</span>
          <select
            value={comparing.sinceId}
            onChange={(e) => {
              comparing.setSinceId(e.target.value);
            }}
          >
            <option value="">nothing</option>
            {comparing.commits.map((c, i) => (
              <option key={c.id} value={c.id}>
                {c.short} {i === 0 ? "(checked out) " : ""}
                {c.title.length > TITLE_MAX ? `${c.title.slice(0, TITLE_MAX - 1)}…` : c.title}
              </option>
            ))}
          </select>
        </label>
      )}
      {status.tone === "error" ? (
        <span className="status is-error" role="alert">
          {status.text}
        </span>
      ) : (
        <span className="status" role="status">
          {status.text}
        </span>
      )}
      {stale && (
        <button className="badge" title={stale} onClick={onStale}>
          Stale
        </button>
      )}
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
      {diagnostics !== null && (
        <button className="act ghost small" aria-pressed={diagnostics} onClick={onDiagnostics}>
          Diagnostics
        </button>
      )}
    </nav>
  );
}
