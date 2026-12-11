import { useEffect, useMemo, useRef, useState } from "react";
import { fmtSet } from "../model/text";
import { outlineKey, outlineRows, type Row } from "../model/outline";
import type { Selection } from "../model/selection";
import type { View, VisibleBox } from "../types";

/**
 * The same diagram for the keyboard and screen readers: a WAI-ARIA tree. Up and Down move,
 * Right opens a box or goes into it, Left closes it or goes to its parent, Enter selects,
 * Home and End go to the ends.
 */
export function Outline({
  view,
  sel,
  boxOf,
  onSelect,
  onToggle,
}: {
  view: View;
  sel: Selection;
  boxOf: Map<string, VisibleBox>;
  onSelect: (s: Selection) => void;
  onToggle: (id: string, opening: boolean) => void;
}): React.JSX.Element {
  const rows = useMemo(() => outlineRows(view), [view]);
  const [focus, setFocus] = useState<string>(rows[0]?.key ?? "");
  const refs = useRef(new Map<string, HTMLLIElement>());
  const current = rows.findIndex((r) => r.key === focus);
  const at = current >= 0 ? current : 0;
  useEffect(() => {
    if (current < 0 && rows.length > 0) setFocus(rows[0].key);
  }, [current, rows]);
  const move = (i: number): void => {
    const r = rows.at(i);
    if (!r) return;
    setFocus(r.key);
    refs.current.get(r.key)?.focus();
  };
  const label = (id: string): string => boxOf.get(id)?.label ?? id;
  const select = (r: Row): void => {
    onSelect(r.kind === "box" ? { kind: "box", id: r.box.id } : { kind: "exchange", id: r.x.id });
  };
  const onKey = (e: React.KeyboardEvent): void => {
    const step = outlineKey(rows, at, e.key);
    if (!step) return;
    if ("to" in step) move(step.to);
    else if ("toggle" in step) onToggle(step.toggle, step.opening);
    else select(step.select);
    e.preventDefault();
  };

  return (
    <div className="outline">
      <ul role="tree" aria-label="Diagram outline" onKeyDown={onKey}>
        {rows.map((r, i) => {
          const selected =
            (r.kind === "box" && sel?.kind === "box" && sel.id === r.box.id) ||
            (r.kind === "exchange" && sel?.kind === "exchange" && sel.id === r.x.id);
          const expandable = r.kind === "box" && r.box.children > 0;
          return (
            <li
              key={r.key}
              ref={(el) => {
                if (el) refs.current.set(r.key, el);
                else refs.current.delete(r.key);
              }}
              role="treeitem"
              aria-level={r.level}
              aria-expanded={expandable ? r.box.open : undefined}
              aria-selected={selected}
              tabIndex={i === at ? 0 : -1}
              className={`o-${r.kind}${selected ? " sel" : ""}`}
              style={{ paddingLeft: 12 + (r.level - 1) * 18 }}
              onFocus={() => {
                setFocus(r.key);
              }}
              onClick={() => {
                setFocus(r.key);
                select(r);
              }}
            >
              {r.kind === "box" ? (
                <>
                  <span className="twist" aria-hidden="true">
                    {expandable ? (r.box.open ? "▾" : "▸") : "·"}
                  </span>
                  <b>{r.box.label}</b> <span className="kind">{r.box.kind}</span>
                  {r.box.functions > 0 && <span className="kind"> · {r.box.functions} functions</span>}
                </>
              ) : (
                <>
                  Exchange {fmtSet(r.x.given)} For {fmtSet(r.x.got)} with <b>{label(r.x.answerer)}</b>
                  {r.x.when && <span className="kind"> when {r.x.when}</span>}
                </>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
