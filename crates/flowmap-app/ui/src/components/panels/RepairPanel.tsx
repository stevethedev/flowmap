import { useState } from "react";
import { repairKey, siteDiff } from "../../model/upkeep";
import type { Candidate, Health, Repoint } from "../../types";

/**
 * Use cases that no longer find their code, and line sites that a key would keep (design:
 * Teaching Flowmap, Upkeep). Each place a broken one may have gone is from a name in the code
 * and can be previewed before anything is written; a key site is offered once.
 */
export function RepairPanel({
  broken,
  offers,
  titleOf,
  tried,
  busy,
  onTry,
  onBack,
  onRepoint,
  onRemove,
  onPick,
  onDecline,
  onClose,
}: {
  broken: readonly Health[];
  offers: readonly Health[];
  titleOf: (id: string) => string;
  /** The repair on the canvas, by its key, while one is previewed. */
  tried: string | null;
  /** An analysis is running: a preview would take the canvas from under it. */
  busy: boolean;
  /** Each returns null, or why nothing changed. */
  onTry: (useCase: string, to: Candidate) => Promise<string | null>;
  onBack: () => void;
  onRepoint: (useCase: string, to: Repoint) => Promise<string | null>;
  onRemove: (useCase: string) => Promise<string | null>;
  /** Lets the person find the function through search, then point the use case at it. */
  onPick: (useCase: string) => void;
  onDecline: (useCase: string) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [confirming, setConfirming] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (f: () => Promise<string | null>): Promise<void> => {
    setWorking(true);
    try {
      setError(await f());
    } finally {
      setWorking(false);
    }
  };

  return (
    <aside className="repair" aria-label="Use cases that need attention">
      <h2>Use cases that need attention</h2>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
        {tried !== null && (
          <button className="act ghost" onClick={onBack}>
            Back to the diagram
          </button>
        )}
      </p>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {broken.length === 0 && offers.length === 0 && <p className="ev">Every use case finds its code.</p>}
      {broken.map((h) => {
        const title = titleOf(h.id);
        return (
          <section key={h.id} aria-label={title}>
            <h3>{title}</h3>
            <p className="kind">{h.problem}</p>
            {h.candidates.length === 0 ? (
              <p className="ev">Nothing in the code says where it went.</p>
            ) : (
              <ul className="suggestions">
                {h.candidates.map((c) => (
                  <li key={`${c.entry} ${c.site ?? ""}`} className={tried === repairKey(h.id, c) ? "tried" : undefined}>
                    <div className="what">
                      <strong>{c.why}</strong>
                      <small>
                        <code>{c.entry}</code>
                        {c.site && (
                          <>
                            {" "}
                            at <code>{c.site}</code>
                          </>
                        )}
                      </small>
                    </div>
                    <button
                      className="act ghost small"
                      aria-label={`Preview ${c.entry}`}
                      disabled={working || busy}
                      onClick={() => void run(() => onTry(h.id, c))}
                    >
                      Preview
                    </button>
                    <button
                      className="act small"
                      aria-label={`Re-point ${title} to ${c.entry}`}
                      disabled={working}
                      onClick={() => void run(() => onRepoint(h.id, { kind: "candidate", id: repairKey(h.id, c) }))}
                    >
                      Re-point
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <p>
              <button
                className="act ghost small"
                aria-label={`Pick a function for ${title}`}
                onClick={() => {
                  onPick(h.id);
                }}
              >
                Pick a function…
              </button>
              {confirming === h.id ? (
                <>
                  <button
                    className="act small"
                    aria-label={`Remove ${title}`}
                    disabled={working}
                    onClick={() => void run(() => onRemove(h.id))}
                  >
                    Remove
                  </button>
                  <button
                    className="act ghost small"
                    onClick={() => {
                      setConfirming(null);
                    }}
                  >
                    Keep
                  </button>
                </>
              ) : (
                <button
                  className="act ghost small"
                  aria-label={`Remove ${title}…`}
                  onClick={() => {
                    setConfirming(h.id);
                  }}
                >
                  Remove…
                </button>
              )}
            </p>
          </section>
        );
      })}
      {offers.map((h) => {
        const title = titleOf(h.id);
        return (
          <section key={`key ${h.id}`} aria-label={`Key site for ${title}`}>
            <h3>Make {title} survive edits above it?</h3>
            <p className="kind">A line site moves when code above it changes; the key of the call it is handed to does not.</p>
            <pre className="diff">{siteDiff(h.site, h.key_site).join("\n")}</pre>
            <p>
              <button
                className="act small"
                aria-label={`Switch ${title} to its key site`}
                disabled={working}
                onClick={() => void run(() => onRepoint(h.id, { kind: "key" }))}
              >
                Switch
              </button>
              <button
                className="act ghost small"
                aria-label={`Keep the line site of ${title}`}
                disabled={working}
                onClick={() => void run(() => onDecline(h.id))}
              >
                Keep the line
              </button>
            </p>
          </section>
        );
      })}
    </aside>
  );
}
