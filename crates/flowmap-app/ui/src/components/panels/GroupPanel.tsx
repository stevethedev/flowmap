import { useState } from "react";
import { editOf, formOf, formProblem, tickable, toggled, type GroupForm } from "../../model/groups";
import type { GroupDraft, GroupEdit } from "../../types";

/**
 * Makes or edits a group (design: Groups): a name, a note, and which of the parent's boxes it holds. The
 * checkboxes are the way in from the keyboard; boxes Shift- or Cmd-clicked on the canvas arrive ticked.
 */
export function GroupPanel({
  draft,
  problem,
  picked,
  onSave,
  onClose,
}: {
  /** Not read yet (null) unless `problem` says why there is none. */
  draft: GroupDraft | null;
  problem: string | null;
  /** Boxes picked on the canvas, ticked at first. */
  picked: readonly string[];
  /** Writes the group; null, or why it was not written. */
  onSave: (edit: GroupEdit) => Promise<string | null>;
  onClose: () => void;
}): React.JSX.Element {
  const [form, setForm] = useState<GroupForm | null>(null);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const shown = form ?? (draft ? formOf(draft, picked) : null);
  const editing = draft?.group != null;
  const missing = shown ? formProblem(shown) : null;

  const save = async (): Promise<void> => {
    if (!draft || !shown) return;
    setWorking(true);
    try {
      setError(await onSave(editOf(draft, shown)));
    } finally {
      setWorking(false);
    }
  };

  return (
    <aside className="teach group-panel" aria-label={editing ? "Edit a group" : "Make a group"}>
      <h2>{editing ? "Edit group" : "Make a group"}</h2>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      {problem ? (
        <p className="error" role="alert">
          {problem}
        </p>
      ) : !draft || !shown ? (
        <p className="ev">Reading…</p>
      ) : (
        <>
          <p className="kind">
            A box in {draft.label} that holds the boxes you tick. It is saved in .flowmap/groups.toml, and named by you, not by the code.
          </p>
          <label htmlFor="group-name">Name</label>
          <input
            id="group-name"
            className="field"
            value={shown.name}
            spellCheck={false}
            onChange={(e) => {
              setForm({ ...shown, name: e.target.value });
            }}
          />
          <label htmlFor="group-note">Note (optional)</label>
          <textarea
            id="group-note"
            className="field"
            rows={2}
            value={shown.note}
            onChange={(e) => {
              setForm({ ...shown, note: e.target.value });
            }}
          />
          <fieldset>
            <legend>Holds</legend>
            {draft.children.map((c) => (
              <label key={c.id} className={tickable(c) ? "choice" : "choice is-held"}>
                <input
                  type="checkbox"
                  checked={c.by_pattern !== null || shown.ticked.has(c.id)}
                  disabled={!tickable(c)}
                  onChange={() => {
                    setForm(toggled(shown, c.id));
                  }}
                />
                <span>
                  {c.label}
                  {c.held_by !== null && <span className="why"> in {c.held_by}</span>}
                  {c.by_pattern !== null && (
                    <span className="why">
                      {" "}
                      by <code>{c.by_pattern}</code>
                    </span>
                  )}
                </span>
              </label>
            ))}
          </fieldset>
          {shown.kept.length > 0 && (
            <fieldset>
              <legend>Kept as written</legend>
              {shown.kept.map((k) => (
                <p key={k} className="kept">
                  <code>{k}</code>
                  <button
                    className="link"
                    aria-label={`Remove ${k}`}
                    onClick={() => {
                      setForm({ ...shown, kept: shown.kept.filter((x) => x !== k) });
                    }}
                  >
                    Remove
                  </button>
                </p>
              ))}
            </fieldset>
          )}
          {missing && <p className="kind">{missing}</p>}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <p>
            <button className="act" disabled={missing !== null || working} onClick={() => void save()}>
              {editing ? "Save group" : "Make group"}
            </button>
          </p>
        </>
      )}
    </aside>
  );
}
