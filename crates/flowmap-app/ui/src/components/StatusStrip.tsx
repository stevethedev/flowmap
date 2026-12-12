/** What the window last said: news, or that something failed. */
export interface Status {
  readonly text: string;
  readonly tone: "info" | "error";
}

/** The canvas's bottom left: the live regions, and the Stale badge for a file mid-edit. */
export function StatusStrip({ status, stale, onStale }: { status: Status; stale: string | null; onStale: () => void }): React.JSX.Element {
  return (
    <div className="status-strip">
      {status.tone === "error" ? (
        <span className="status is-error" role="alert" title={status.text}>
          {status.text}
        </span>
      ) : (
        <span className="status" role="status" title={status.text}>
          {status.text}
        </span>
      )}
      {stale && (
        <button className="badge" title={stale} onClick={onStale}>
          Stale
        </button>
      )}
    </div>
  );
}
