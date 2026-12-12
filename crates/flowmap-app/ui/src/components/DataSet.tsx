import { useState } from "react";
import { EMPTY } from "../model/text";
import type { Note } from "../types";
import { useUi } from "../ui";

/**
 * A set, each datum clickable; long sets show their first items and a count. The count shows the
 * rest, or calls `onMore` where the set may not grow (a card ELK sized for its first items).
 */
export function DataSet({ items, max = 3, onMore }: { items: string[]; max?: number; onMore?: () => void }): React.JSX.Element {
  const ui = useUi();
  const [all, setAll] = useState(false);
  if (items.length === 0) return <span className="set is-empty">{EMPTY}</span>;
  const shown = all ? items : items.slice(0, max);
  const more = items.length - shown.length;
  // On a card the count selects the row rather than showing the rest here: it says so.
  const selectsRow = onMore ? `Select this exchange to see all ${items.length}` : undefined;
  return (
    <span className="set">
      {"{"}
      {shown.map((d, i) => (
        <span key={d}>
          {i > 0 && ", "}
          <button
            className={`datum m-${ui.mark(d)}`}
            onClick={(e) => {
              e.stopPropagation();
              ui.pickDatum(d);
            }}
            title={`Trace ${d}`}
          >
            {d}
          </button>
        </span>
      ))}
      {more > 0 && (
        <button
          className="more"
          aria-label={selectsRow}
          title={selectsRow}
          onClick={(e) => {
            e.stopPropagation();
            if (onMore) onMore();
            else setAll(true);
          }}
        >
          , +{more}
        </button>
      )}
      {"}"}
    </span>
  );
}

export function NoteLine({ n, max = 3 }: { n: Note; max?: number }): React.JSX.Element {
  return (
    <div className={`note v-${n.verb}`}>
      <b>{n.verb}</b> <DataSet items={n.data} max={max} />
      {n.from.length > 0 && (
        <>
          {" "}
          from <DataSet items={n.from} max={max} />
        </>
      )}
    </div>
  );
}
