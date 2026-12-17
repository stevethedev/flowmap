import { useEffect, useMemo, useState } from "react";
import { EFFECTS, emptyForm, entryOf, previewLines, saveBlock, scopeLabel, type TeachForm } from "../../model/teach";
import type { Key, Preview, Reach, Teach, UnknownCall } from "../../types";

/**
 * Teaches Flowmap a call it could not follow (design: Teaching Flowmap): what it does in
 * plain words, the argument it sends clicked in the code, where the entry applies, then a
 * preview on the canvas before anything is written to `.flowmap/catalog.toml`.
 */
export function TeachPanel({
  call,
  actors,
  previewing,
  toToml,
  reach,
  onPreview,
  onSave,
  onBack,
  onClose,
}: {
  call: UnknownCall;
  /** Actors the view names, offered as the one the call reaches. */
  actors: readonly string[];
  /** Whether a preview is on the canvas; one let go elsewhere (an update, another use case) is not. */
  previewing: boolean;
  toToml: (entry: Teach) => Promise<string>;
  reach: (keys: Key[]) => Promise<Reach[]>;
  /** Shows the entry's effect on the canvas; a preview, why there is none, or null when it was let go. */
  onPreview: (toml: string) => Promise<Preview | string | null>;
  /** Writes the entry; null, or why it was not written. */
  onSave: (toml: string) => Promise<string | null>;
  /** Puts the diagram back as it was before the preview. */
  onBack: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const [form, setForm] = useState<TeachForm>(() => emptyForm(call));
  // Not yet counted (undefined), or could not be (null).
  const [reaches, setReaches] = useState<readonly Reach[] | null | undefined>(undefined);
  // The TOML for an entry, kept with the entry it was made from.
  const [generated, setGenerated] = useState<{ entry: Teach; text: string } | null>(null);
  const [edited, setEdited] = useState<string | null>(null);
  const [shown, setShown] = useState<{ toml: string; preview: Preview } | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A preview or a save under way; a pending preview can still be let go with Back.
  const [pending, setPending] = useState<"preview" | "save" | null>(null);
  const working = pending !== null;

  const made = useMemo(() => entryOf(form, call), [form, call]);
  const choice = EFFECTS.find((e) => e.id === form.effect);
  const toml = edited ?? ("entry" in made && generated?.entry === made.entry ? generated.text : "");

  useEffect(() => {
    let live = true;
    reach([...call.keys]).then(
      (r) => {
        if (live) setReaches(r);
      },
      () => {
        if (live) setReaches(null);
      },
    );
    return (): void => {
      live = false;
    };
  }, [call, reach]);

  useEffect(() => {
    if (!("entry" in made)) return;
    const { entry } = made;
    let live = true;
    toToml(entry).then(
      (text) => {
        if (live) setGenerated({ entry, text });
      },
      (e: unknown) => {
        if (live) setError(String(e));
      },
    );
    return (): void => {
      live = false;
    };
  }, [made, toToml]);

  // Any change to what would be written takes the preview away, or the one still pending: it showed something else.
  const change = (f: () => void): void => {
    f();
    setError(null);
    if (shown || working) {
      setShown(null);
      onBack();
    }
  };
  const update = (over: Partial<TeachForm>): void => {
    change(() => {
      setForm((f) => ({ ...f, ...over }));
    });
  };

  const preview = async (): Promise<void> => {
    setPending("preview");
    try {
      const p = await onPreview(toml);
      if (typeof p === "string") setError(p);
      else if (p) setShown({ toml, preview: p });
    } finally {
      setPending(null);
    }
  };
  const save = async (): Promise<void> => {
    setPending("save");
    try {
      const e = await onSave(toml);
      if (e) setError(e);
    } finally {
      setPending(null);
    }
  };

  const current = previewing && shown && shown.toml === toml ? shown.preview : null;
  const blocked = saveBlock(current);
  const problem = edited === null && "problem" in made ? made.problem : null;

  return (
    <aside className="teach" aria-label="Teach Flowmap a call">
      <h2>Teach Flowmap a call</h2>
      <p className="kind">Flowmap cannot see into this call. Say what it does; nothing is written until you save.</p>
      <p>
        <button className="act ghost" onClick={onClose}>
          Back to the inspector
        </button>
      </p>
      <p className="call">
        <code>{call.callee}</code>
        <code>(</code>
        {call.args.map((a, i) => (
          <span key={i}>
            {i > 0 && <code>, </code>}
            <button
              className="arg"
              aria-pressed={form.arg === i}
              disabled={!choice?.arg}
              onClick={() => {
                update({ arg: i });
              }}
            >
              {a}
            </button>
          </span>
        ))}
        <code>)</code>
      </p>
      <p className="kind">
        <code>{call.site}</code>
      </p>

      <fieldset>
        <legend>What does it do?</legend>
        {EFFECTS.map((e) => (
          <label key={e.id} className="choice">
            <input
              type="radio"
              name="effect"
              value={e.id}
              checked={form.effect === e.id}
              onChange={() => {
                update({ effect: e.id });
              }}
            />
            {e.label}
          </label>
        ))}
      </fieldset>

      {choice?.actor && (
        <p>
          <label htmlFor="teach-actor">Who it reaches</label>
          <input
            id="teach-actor"
            className="field"
            list="teach-actors"
            value={form.actor}
            spellCheck={false}
            onChange={(e) => {
              update({ actor: e.target.value });
            }}
          />
          <datalist id="teach-actors">
            {actors.map((a) => (
              <option key={a} value={a} />
            ))}
          </datalist>
        </p>
      )}

      <fieldset>
        <legend>Where it applies</legend>
        {call.keys.map((k, i) => (
          <label key={k.function} className="choice">
            <input
              type="radio"
              name="scope"
              value={String(i)}
              checked={form.key.function === k.function && form.key.module === k.module}
              onChange={() => {
                update({ key: k });
              }}
            />
            {scopeLabel(k, reaches?.[i] ?? null)}
          </label>
        ))}
        {reaches === undefined && <small className="kind">Counting calls across use cases…</small>}
        {reaches === null && <small className="kind">Calls in other use cases could not be counted.</small>}
      </fieldset>

      {problem && <p className="kind">{problem}</p>}

      <details>
        <summary>Advanced: TOML</summary>
        <label htmlFor="teach-toml">Catalog entry</label>
        <textarea
          id="teach-toml"
          className="field toml"
          rows={7}
          spellCheck={false}
          value={toml}
          onChange={(e) => {
            const text = e.target.value;
            change(() => {
              setEdited(text);
            });
          }}
        />
        {edited !== null && (
          <p className="kind">
            Edited by hand: the choices above no longer apply.{" "}
            <button
              className="act ghost small"
              onClick={() => {
                change(() => {
                  setEdited(null);
                });
              }}
            >
              Use the choices
            </button>
          </p>
        )}
      </details>

      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}

      {current && (
        <section aria-label="Preview" className="preview">
          <h3>Preview, not saved</h3>
          <ul>
            {previewLines(current).map((l) => (
              <li key={l}>{l}</li>
            ))}
          </ul>
          {blocked && <p className="kind">{blocked}</p>}
        </section>
      )}

      <p className="teach-actions">
        <button className="act" disabled={working || toml.trim() === ""} onClick={() => void preview()}>
          Preview
        </button>
        {current && (
          <button className="act" disabled={working || blocked !== null} onClick={() => void save()}>
            Save to catalog
          </button>
        )}
        {(current || pending === "preview") && (
          <button
            className="act ghost"
            onClick={() => {
              setShown(null);
              onBack();
            }}
          >
            Back
          </button>
        )}
      </p>
    </aside>
  );
}
