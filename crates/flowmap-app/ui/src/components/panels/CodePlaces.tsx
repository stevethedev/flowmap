import { useEffect, useState } from "react";
import { backend, type Editors } from "../../backend";
import type { CodeTarget } from "../../types";
import { useUi } from "../../ui";

/** Where a box or a line is in the code, each place a button that opens it in the editor. */
/** The editors, asked for once: every selection shows them. */
let editorsAsked: Promise<Editors> | null = null;
function editorsOnce(): Promise<Editors> {
  editorsAsked ??= backend.editors().catch((e: unknown) => {
    editorsAsked = null;
    throw e;
  });
  return editorsAsked;
}

export function CodePlaces({ target }: { target: CodeTarget }): React.JSX.Element | null {
  const ui = useUi();
  const [places, setPlaces] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editors, setEditors] = useState<Editors | null>(null);
  const key = JSON.stringify(target);
  useEffect(() => {
    let live = true;
    setPlaces(null);
    setError(null);
    backend.codePlaces(target, ui.open).then(
      (p) => {
        if (live) setPlaces(p);
      },
      () => {
        if (live) setPlaces([]);
      },
    );
    return (): void => {
      live = false;
    };
    // `key` stands for `target`, which is a new object on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, ui.open]);
  useEffect(() => {
    editorsOnce().then(setEditors, () => {});
  }, []);
  if (!places || places.length === 0) return null;
  const shown = places.slice(0, 12);
  return (
    <section className="code">
      <h3>In the code</h3>
      <div className="code-places">
        {shown.map((p, i) => (
          <button
            key={p}
            className="link"
            title={`Open ${p}`}
            onClick={() => {
              setError(null);
              backend.openCode(target, ui.open, i).catch((e: unknown) => {
                setError(String(e));
              });
            }}
          >
            {p}
          </button>
        ))}
        {places.length > shown.length && <small>+{places.length - shown.length} more</small>}
      </div>
      {editors && (
        <label className="editor-pick">
          Opens in{" "}
          <select
            value={editors.chosen}
            onChange={(e) => {
              const chosen = e.target.value;
              backend.setEditor(chosen).then(
                () => {
                  const next = { ...editors, chosen };
                  editorsAsked = Promise.resolve(next);
                  setEditors(next);
                },
                (err: unknown) => {
                  setError(String(err));
                },
              );
            }}
          >
            {editors.known.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
