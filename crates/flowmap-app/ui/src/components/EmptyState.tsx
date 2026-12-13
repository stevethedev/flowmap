import { Mark } from "./Mark";

/** What the stage shows with no diagram: a folder with no use cases, or no folder yet. */
export function EmptyState({
  opened,
  problem,
  busy,
  onFindUseCases,
  onOpenFolder,
}: {
  /** Whether a folder is open. */
  opened: boolean;
  problem: string | null;
  busy: boolean;
  onFindUseCases: () => void;
  onOpenFolder: () => void;
}): React.JSX.Element {
  if (!problem) {
    return (
      <div className="empty">
        <Mark size={56} className="empty-mark" />
        <h2>Open a folder to see how its data flows</h2>
        <p>Flowmap reads the code and never runs it.</p>
        {!opened && (
          <p>
            <button className="act" disabled={busy} onClick={onOpenFolder}>
              Open folder…
            </button>
          </p>
        )}
      </div>
    );
  }
  return (
    <div className="empty">
      <h2>No use cases here</h2>
      <p>{problem}.</p>
      <p>
        <button className="act" onClick={onFindUseCases}>
          Find use cases in the code
        </button>
      </p>
      <p>
        Or add <code>.flowmap/use-cases.toml</code> with one table per use case: <code>source</code>, <code>tsconfig</code>,{" "}
        <code>entry</code>, <code>actor</code>, and optionally <code>event</code> and <code>site</code>.
      </p>
    </div>
  );
}
