import { useState } from "react";
import { startProblem } from "../../model/start";
import type { Draft } from "../../types";

/**
 * Starts a use case here (design: Teaching Flowmap): where it starts, read from the analysis,
 * a title that begins as the function's name, and who starts it, which no one guesses.
 */
export function StartPanel({
  draft,
  problem,
  actors,
  onStart,
  onClose,
}: {
  /** Not read yet (null) unless `problem` says why there is none. */
  draft: Draft | null;
  problem: string | null;
  actors: readonly string[];
  /** Adds the use case; null, or why it was not added. */
  onStart: (title: string, actor: string) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [title, setTitle] = useState<string | null>(null);
  const [actor, setActor] = useState("");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const shown = title ?? draft?.title ?? "";
  const missing = startProblem(shown, actor);

  const start = async (): Promise<void> => {
    setWorking(true);
    try {
      setError(await onStart(shown.trim(), actor.trim()));
    } finally {
      setWorking(false);
    }
  };

  return (
    <aside className="start" aria-label="Start a use case">
      <h2>Start a use case here</h2>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {problem ? (
        <p className="error" role="alert">
          {problem}
        </p>
      ) : !draft ? (
        <p className="ev">Reading…</p>
      ) : (
        <>
          <p className="kind">It runs from here, alone, as its own diagram. It is added to .flowmap/use-cases.toml.</p>
          <p>
            <code>{draft.entry}</code>
          </p>
          {draft.site && (
            <p className="kind">
              The function made at <code>{draft.site}</code>
            </p>
          )}
          <p>
            <label htmlFor="start-title">Title</label>
            <input
              id="start-title"
              className="field"
              value={shown}
              spellCheck={false}
              onChange={(e) => {
                setTitle(e.target.value);
              }}
            />
          </p>
          <p>
            <label htmlFor="start-actor">Who starts it</label>
            <input
              id="start-actor"
              className="field"
              list="start-actors"
              value={actor}
              spellCheck={false}
              onChange={(e) => {
                setActor(e.target.value);
              }}
            />
            <datalist id="start-actors">
              {actors.map((a) => (
                <option key={a} value={a} />
              ))}
            </datalist>
          </p>
          {missing && <p className="kind">{missing}</p>}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <p>
            <button className="act" disabled={missing !== null || working} onClick={() => void start()}>
              Add use case
            </button>
          </p>
        </>
      )}
    </aside>
  );
}
