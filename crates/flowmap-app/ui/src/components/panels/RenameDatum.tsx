import { useState } from "react";
import { useUi } from "../../ui";

/** Gives the traced datum a name that holds on every line, saved in .flowmap/names.toml. */
export function RenameDatum({ datum }: { datum: string }): React.JSX.Element {
  const ui = useUi();
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(datum.replace(/#\d+$/, ""));
  const [error, setError] = useState<string | null>(null);
  const save = async (n: string): Promise<void> => {
    const e = await ui.rename(datum, n);
    setError(e);
    if (!e) setEditing(false);
  };
  if (!editing) {
    return (
      <p>
        <button
          className="act ghost"
          onClick={() => {
            setEditing(true);
          }}
        >
          Rename
        </button>
      </p>
    );
  }
  return (
    <form
      className="rename"
      onSubmit={(e) => {
        e.preventDefault();
        void save(name);
      }}
    >
      <label htmlFor="rename-datum">Name on every line</label>
      <input
        id="rename-datum"
        className="field"
        value={name}
        autoFocus
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? "rename-error" : undefined}
        onChange={(e) => {
          setName(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            setEditing(false);
          }
        }}
      />
      <div className="row">
        <button className="act" type="submit">
          Save
        </button>
        <button className="act ghost" type="button" onClick={() => void save("")}>
          Use the code's name
        </button>
        <button
          className="act ghost"
          type="button"
          onClick={() => {
            setEditing(false);
          }}
        >
          Cancel
        </button>
      </div>
      {error && (
        <p id="rename-error" className="error" role="alert">
          {error}
        </p>
      )}
    </form>
  );
}
