import { useState } from "react";
import { entryName, groups, isStale, useLabel, type CatalogFilter, type PackageGroup } from "../../model/catalog";
import type { CatalogList, CatalogRow, CatalogUse } from "../../types";

const FILTERS: readonly (readonly [CatalogFilter, string])[] = [
  ["all", "All"],
  ["stale", "Stale"],
  ["dismissed", "Dismissed"],
];

/**
 * The catalog (design: Teaching Flowmap): the project's entries by package, each with the
 * calls and use cases it was applied in, stale ones marked; Flowmap's own folded away and
 * read-only. Edit opens Teach on an entry; Remove asks once more before it writes.
 */
export function CatalogPanel({
  list,
  onEdit,
  onRemove,
  onClose,
}: {
  /** Not read yet (undefined), or could not be (null). */
  list: CatalogList | null | undefined;
  onEdit: (row: CatalogRow) => void;
  /** Removes the entry; null, or why it was not removed. */
  onRemove: (row: CatalogRow) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [filter, setFilter] = useState<CatalogFilter>("all");
  const [confirming, setConfirming] = useState<CatalogRow | null>(null);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const remove = async (row: CatalogRow): Promise<void> => {
    setWorking(true);
    try {
      setError(await onRemove(row));
      setConfirming(null);
    } finally {
      setWorking(false);
    }
  };

  const item = (u: CatalogUse): React.JSX.Element => {
    const { row } = u;
    const name = [row.module, entryName(row)].filter((part) => part !== "").join(" ");
    const stale = list ? isStale(u, list.complete) : false;
    return (
      <li key={`${row.kind}:${String(row.index)}:${name}`} className={stale ? "stale" : undefined}>
        <div className="what">
          <strong>{entryName(row)}</strong>
          <small>
            {row.kind} · {useLabel(u, list?.complete ?? false)}
          </small>
        </div>
        {!row.builtin && confirming === row ? (
          <>
            <button className="act small" disabled={working} aria-label={`Confirm removing ${name}`} onClick={() => void remove(row)}>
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
          !row.builtin && (
            <>
              {row.teach && (
                <button
                  className="act ghost small"
                  aria-label={`Edit ${name}`}
                  onClick={() => {
                    onEdit(row);
                  }}
                >
                  Edit
                </button>
              )}
              <button
                className="act ghost small"
                aria-label={`Remove ${name}`}
                disabled={working}
                onClick={() => {
                  setError(null);
                  setConfirming(row);
                }}
              >
                Remove
              </button>
            </>
          )
        )}
      </li>
    );
  };

  const packages = (gs: readonly PackageGroup[]): React.JSX.Element[] =>
    gs.map((g) => (
      <section key={g.module}>
        <h4>{g.module === "" ? "Methods" : g.module}</h4>
        <ul className="suggestions">{g.entries.map(item)}</ul>
      </section>
    ));

  const shown = list ? groups(list.entries, list.complete, filter) : null;
  const builtinCount = shown?.builtin.reduce((n, g) => n + g.entries.length, 0) ?? 0;

  return (
    <aside className="catalog suggest" aria-label="Catalog">
      <h2>Catalog</h2>
      <p className="kind">
        What Flowmap knows of calls out of the workspace: <code>.flowmap/catalog.toml</code>, then its own.
      </p>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {list === undefined ? (
        <p className="kind" role="status">
          Reading the catalog and counting its use across use cases…
        </p>
      ) : list === null || !shown ? (
        <p className="kind">The catalog could not be read.</p>
      ) : (
        <>
          <fieldset className="filters">
            <legend>Show</legend>
            {FILTERS.map(([id, label]) => (
              <label key={id} className="choice">
                <input
                  type="radio"
                  name="catalog-filter"
                  value={id}
                  checked={filter === id}
                  onChange={() => {
                    setFilter(id);
                  }}
                />
                {label}
              </label>
            ))}
          </fieldset>
          {!list.complete && <p className="kind">Some use cases did not run, so no entry is called stale.</p>}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <section aria-label="This project">
            <h3>This project</h3>
            {shown.ours.length === 0 ? <p className="kind">No entries here.</p> : packages(shown.ours)}
          </section>
          {builtinCount > 0 && (
            <details>
              <summary>
                Built in <small>{builtinCount}</small>
              </summary>
              {packages(shown.builtin)}
            </details>
          )}
        </>
      )}
    </aside>
  );
}
