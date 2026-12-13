import { useState } from "react";
import type { AppUpdate } from "../hooks/useAppUpdate";

/**
 * "Flowmap 0.2.0 is available": install it now (Flowmap restarts) or later. Later hides that version's
 * offer, or its failed install, until the next launch; a newer version shows again. While installing it
 * shows the download's progress. The notes are plain text, never HTML: they come from the release.
 */
export function UpdateBanner({ updates }: { updates: AppUpdate }): React.JSX.Element | null {
  const { state } = updates;
  const [dismissed, setDismissed] = useState<string | null>(null);
  const update = state.status === "available" || state.status === "installing" || state.status === "failed" ? state.update : undefined;
  if (!update || (state.status !== "installing" && dismissed === update.version)) return null;

  if (state.status === "installing") {
    return (
      <section className="update-banner" aria-label="Update">
        {/* Said once; the progress is there to read, not announced as it moves. */}
        <strong role="status">Installing Flowmap {update.version}…</strong>
        <progress max={100} value={state.percent ?? undefined} aria-label="Download progress" />
        <span className="meta">
          {state.percent === null ? "Downloading" : `${String(state.percent)}%`}. Flowmap restarts when it is done.
        </span>
      </section>
    );
  }

  const failed = state.status === "failed";
  return (
    <section className={`update-banner${failed ? " is-error" : ""}`} aria-label="Update">
      <strong role={failed ? "alert" : "status"}>
        {failed ? state.message : `Flowmap ${update.version} is available`}
        <span className="meta"> · you have {update.current}</span>
      </strong>
      {update.notes && (
        <details className="update-notes">
          <summary>What&apos;s new</summary>
          <p>{update.notes}</p>
        </details>
      )}
      <div className="update-actions">
        <button className="act small" onClick={updates.install}>
          {failed ? "Try again" : "Install and restart"}
        </button>
        <button
          className="act ghost small"
          onClick={() => {
            setDismissed(update.version);
          }}
        >
          Later
        </button>
      </div>
    </section>
  );
}
