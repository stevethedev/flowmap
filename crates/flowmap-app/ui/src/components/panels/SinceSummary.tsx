import { edgeLabel } from "../../model/text";
import type { Selection } from "../../model/selection";
import { sinceSentence, type Since } from "../../model/since";

/** Since an earlier commit: how many lines changed, and what is gone, which the diagram cannot show. */
export function SinceSummary({
  since,
  label,
  onSelect,
}: {
  since: Since;
  label: (id: string) => string;
  onSelect: (s: Selection) => void;
}): React.JSX.Element {
  const { cmp, commit } = since;
  const removedBoxes = cmp.boxes.filter((b) => b.change === "removed");
  const removed = cmp.exchanges.filter((x) => x.change === "removed");
  const added = cmp.boxes.filter((b) => b.change === "added");
  const empty = cmp.boxes.length + cmp.exchanges.length + cmp.changed.length + cmp.inside.length === 0;
  return (
    <section className="since">
      <h3>
        Since <code>{commit.short}</code>
      </h3>
      <p className="ev">{commit.title}</p>
      {empty ? (
        <p className="kind">Nothing shown here differs. Open boxes to look inside them.</p>
      ) : (
        <>
          <p className="kind">{sinceSentence(cmp)}</p>
          {added.map((b) => (
            <p key={b.id} className="ev">
              <span className="since-badge">new</span>{" "}
              <button
                className="link"
                onClick={() => {
                  onSelect({ kind: "box", id: b.id });
                }}
              >
                {b.label}
              </button>
            </p>
          ))}
          {cmp.inside.map((id) => (
            <p key={id} className="ev">
              <span className="since-badge inside">changed inside</span>{" "}
              <button
                className="link"
                onClick={() => {
                  onSelect({ kind: "box", id });
                }}
              >
                {label(id)}
              </button>
            </p>
          ))}
          {(removedBoxes.length > 0 || removed.length > 0) && <p className="kind">Gone since then</p>}
          {removedBoxes.map((b) => (
            <p key={b.id} className="ev gone">
              {b.label} <small>{b.kind}</small>
            </p>
          ))}
          {removed.map((x, i) => {
            const [a, b] = edgeLabel(x.was_given, x.was_got);
            return (
              <p key={i} className="ev gone">
                {label(x.asker)} → {label(x.answerer)}
                <br />
                <code>
                  {a} {b}
                </code>
              </p>
            );
          })}
        </>
      )}
    </section>
  );
}
