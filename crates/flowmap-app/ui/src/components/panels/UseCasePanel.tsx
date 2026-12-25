import { useState } from "react";
import type { Opened } from "../../types";

type Summary = Opened["cases"][number];

/** Renames or removes the use case on screen; its id, and the views saved under it, stay with a rename. */
export function UseCasePanel({
  summary,
  onRename,
  onRemove,
  onClose,
}: {
  summary: Summary;
  /** Each returns null, or why nothing changed. */
  onRename: (title: string) => Promise<string | null>;
  onRemove: () => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [title, setTitle] = useState(summary.title);
  const [confirming, setConfirming] = useState(false);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const changed = title.trim() !== "" && title.trim() !== summary.title;

  const run = async (f: () => Promise<string | null>): Promise<void> => {
    setWorking(true);
    try {
      setError(await f());
    } finally {
      setWorking(false);
    }
  };

  return (
    <aside className="use-case" aria-label="Use case">
      <h2>{summary.title}</h2>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      <p className="kind">
        <code>{summary.entry}</code> · {summary.actor}
      </p>
      <p>
        <label htmlFor="use-case-title">Title</label>
        <input
          id="use-case-title"
          className="field"
          value={title}
          spellCheck={false}
          onChange={(e) => {
            setTitle(e.target.value);
          }}
        />
      </p>
      <p>
        <button className="act" disabled={!changed || working} onClick={() => void run(() => onRename(title.trim()))}>
          Rename
        </button>
      </p>
      <p>
        {confirming ? (
          <>
            <button className="act small" disabled={working} aria-label={`Remove ${summary.title}`} onClick={() => void run(onRemove)}>
              Remove
            </button>
            <button
              className="act ghost small"
              onClick={() => {
                setConfirming(false);
              }}
            >
              Keep
            </button>
          </>
        ) : (
          <button
            className="act ghost"
            onClick={() => {
              setConfirming(true);
            }}
          >
            Remove…
          </button>
        )}
      </p>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </aside>
  );
}
