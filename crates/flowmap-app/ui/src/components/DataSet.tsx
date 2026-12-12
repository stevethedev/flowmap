import { useState } from "react";
import { EMPTY } from "../model/text";
import type { Note } from "../types";
import { useUi } from "../ui";

/**
 * A set, each datum clickable; long sets show their first items and a count. On a row that can be
 * selected (a card ELK sized for its first items), `onRow` selects it: from the count, which may not
 * grow the set, and from a datum where nothing can be traced.
 */
export function DataSet({ items, max = 3, onRow }: { items: string[]; max?: number; onRow?: () => void }): React.JSX.Element {
  const ui = useUi();
  const [all, setAll] = useState(false);
  if (items.length === 0) return <span className="set is-empty">{EMPTY}</span>;
  const shown = all ? items : items.slice(0, max);
  const more = items.length - shown.length;
  // On a card the count selects the row rather than showing the rest here: it says so.
  const selectsRow = onRow ? `Select this exchange to see all ${items.length}` : undefined;
  return (
    <span className="set">
      {"{"}
      {shown.map((d, i) => {
        // A datum traces where it can; else it selects its row, if it has one; else it is text.
        const pick = ui.canTrace
          ? (): void => {
              ui.pickDatum(d);
            }
          : onRow;
        const cls = `datum m-${ui.mark(d)}`;
        return (
          <span key={d}>
            {i > 0 && ", "}
            {pick ? (
              <button
                className={cls}
                onClick={(e) => {
                  e.stopPropagation();
                  pick();
                }}
                title={ui.canTrace ? `Trace ${d}` : undefined}
              >
                {d}
              </button>
            ) : (
              <span className={cls}>{d}</span>
            )}
          </span>
        );
      })}
      {more > 0 && (
        <button
          className="more"
          aria-label={selectsRow}
          title={selectsRow}
          onClick={(e) => {
            e.stopPropagation();
            if (onRow) onRow();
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
