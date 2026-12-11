import { useState } from "react";
import type { SuggestedUseCase } from "../../types";

/** Use cases the code seems to have, to add to .flowmap/use-cases.toml (spec: Rule 6.13). */
export function SuggestionsPanel({
  found,
  onAdd,
  onClose,
}: {
  found: SuggestedUseCase[] | null;
  onAdd: (id: string) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [filter, setFilter] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState<string | null>(null);
  const shown = (found ?? []).filter((s) => `${s.title} ${s.entry} ${s.actor}`.toLowerCase().includes(filter.trim().toLowerCase()));
  const groups: [string, SuggestedUseCase[]][] = [
    ["Routes", shown.filter((s) => s.actor === "Client")],
    ["Queue stages", shown.filter((s) => s.actor === "Queue")],
  ];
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
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          {groups
            .filter(([, xs]) => xs.length > 0)
            .map(([name, xs]) => (
              <section key={name}>
                <h3>
                  {name} <small>{xs.length}</small>
                </h3>
                <ul className="suggestions">
                  {xs.map((s) => (
                    <li key={s.id}>
                      <div className="what">
                        <strong>{s.title}</strong>
                        <small>{s.at}</small>
                      </div>
                      <button
                        className="act small"
                        disabled={adding !== null}
                        aria-label={`Add ${s.title}`}
                        onClick={() => {
                          setAdding(s.id);
                          void onAdd(s.id)
                            .then(setError, (e: unknown) => {
                              setError(String(e));
                            })
                            .finally(() => {
                              setAdding(null);
                            });
                        }}
                      >
                        {adding === s.id ? "Adding…" : "Add"}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
        </>
      )}
    </aside>
  );
}
