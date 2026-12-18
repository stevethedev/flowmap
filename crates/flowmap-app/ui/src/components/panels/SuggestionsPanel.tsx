import { useState } from "react";
import { groups, progressLabel, rankLabel, stillChosen } from "../../model/suggest";
import type { Rank, SuggestedUseCase } from "../../types";

/**
 * Use cases the code seems to have (spec: Rule 6.13; design: Teaching Flowmap), grouped by
 * package or folder and ranked by what each reaches once it has run in the background. Try
 * shows one's diagram before it is added; those already added open instead.
 */
export function SuggestionsPanel({
  found,
  ranks,
  progress,
  tried,
  busy,
  onTry,
  onBack,
  onAdd,
  onOpen,
  onClose,
}: {
  found: SuggestedUseCase[] | null;
  /** Each suggestion's reach once it has run, by id. */
  ranks: ReadonlyMap<string, Rank>;
  progress: { done: number; total: number } | null;
  /** The suggestion on the canvas, while one is tried. */
  tried: string | null;
  /** A use case is being analyzed: its diagram will take the canvas, so nothing is tried meanwhile. */
  busy: boolean;
  /** Shows a suggestion's diagram; null, or why it could not run. */
  onTry: (id: string) => Promise<string | null>;
  onBack: () => void;
  /** Adds the suggestions; null, or why they were not added. */
  onAdd: (ids: string[]) => Promise<string | null>;
  /** Opens a use case already added, by its id. */
  onOpen: (caseId: string) => void;
  onClose: () => void;
}): React.JSX.Element {
  const [filter, setFilter] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const [chosen, setChosen] = useState<readonly string[]>([]);
  const words = filter.trim().toLowerCase();
  const shown = (found ?? []).filter((s) => `${s.title} ${s.entry} ${s.actor} ${s.package ?? ""}`.toLowerCase().includes(words));
  const status = progressLabel(progress);
  const trying = found?.find((s) => s.id === tried) ?? null;
  const pending = stillChosen(chosen, found);

  const act = async (f: () => Promise<string | null>): Promise<void> => {
    setWorking(true);
    setError(null);
    try {
      setError(await f());
    } catch (e) {
      setError(String(e));
    } finally {
      setWorking(false);
    }
  };
  const add = (ids: string[]): void => {
    void act(async () => {
      const e = await onAdd(ids);
      if (!e) setChosen([]);
      return e;
    });
  };

  return (
    <aside className="suggest" aria-label="Find use cases">
      <h2>Find use cases</h2>
      <p className="kind">
        Read from the code; nothing runs. Adding one writes it to <code>.flowmap/use-cases.toml</code> and opens it.
      </p>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {trying && (
        <section className="trying" aria-label="Trying">
          <p>
            <strong>{trying.title}</strong> <span className="kind">Preview, not saved</span>
          </p>
          <p>
            {trying.added === null ? (
              <button
                className="act small"
                disabled={working}
                aria-label={`Add ${trying.title}`}
                onClick={() => {
                  add([trying.id]);
                }}
              >
                Add
              </button>
            ) : (
              <button
                className="act small"
                aria-label={`Open ${trying.title}`}
                onClick={() => {
                  if (trying.added !== null) onOpen(trying.added);
                }}
              >
                Open
              </button>
            )}
            <button className="act ghost small" onClick={onBack}>
              Back
            </button>
          </p>
        </section>
      )}
      {found === null ? (
        <p className="kind" role="status">
          Reading the code…
        </p>
      ) : found.length === 0 ? (
        <p className="kind">No routes or queue stages found. A use case can still be added by hand.</p>
      ) : (
        <>
          <label className="filter" htmlFor="suggest-filter">
            Filter
          </label>
          <input
            id="suggest-filter"
            className="field filter"
            value={filter}
            spellCheck={false}
            onChange={(e) => {
              setFilter(e.target.value);
            }}
          />
          {status && (
            <p className="kind" role="status">
              {status}
            </p>
          )}
          {pending.length > 0 && (
            <p>
              <button
                className="act"
                disabled={working}
                onClick={() => {
                  add(pending);
                }}
              >
                Add {pending.length} chosen
              </button>
            </p>
          )}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          {groups(shown, ranks).map((g) => (
            <section key={g.name} aria-label={g.name}>
              <h3>
                {g.name} <small>{g.rows.length}</small>
              </h3>
              <ul className="suggestions">
                {g.rows.map((s) => {
                  const rank = ranks.get(s.id);
                  return (
                    <li key={s.id}>
                      {s.added === null && (
                        <input
                          type="checkbox"
                          aria-label={`Choose ${s.title}`}
                          checked={chosen.includes(s.id)}
                          onChange={(e) => {
                            const on = e.target.checked;
                            setChosen((c) => (on ? [...c, s.id] : c.filter((x) => x !== s.id)));
                          }}
                        />
                      )}
                      <div className="what">
                        <strong>{s.title}</strong>
                        <small>
                          {s.at} · {s.actor}
                        </small>
                        {rank && <small className="reach">{rankLabel(rank)}</small>}
                      </div>
                      <button
                        className="act ghost small"
                        disabled={working || busy}
                        aria-pressed={tried === s.id}
                        aria-label={`Try ${s.title}`}
                        onClick={() => void act(() => onTry(s.id))}
                      >
                        Try
                      </button>
                      {s.added === null ? (
                        <button
                          className="act small"
                          disabled={working}
                          aria-label={`Add ${s.title}`}
                          onClick={() => {
                            add([s.id]);
                          }}
                        >
                          Add
                        </button>
                      ) : (
                        <button
                          className="act small"
                          aria-label={`Open ${s.title}`}
                          onClick={() => {
                            if (s.added !== null) onOpen(s.added);
                          }}
                        >
                          Open
                        </button>
                      )}
                    </li>
                  );
                })}
              </ul>
            </section>
          ))}
        </>
      )}
    </aside>
  );
}
