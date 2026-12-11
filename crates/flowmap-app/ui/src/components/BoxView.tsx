import { memo } from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import { shownNotes } from "../layout";
import { countsFunctions } from "../model/boxes";
import { SINCE_BADGE } from "../model/since";
import type { VisibleBox } from "../types";
import { useUi } from "../ui";
import { NoteLine } from "./DataSet";

export type BoxData = { box: VisibleBox };
export type BoxNode = Node<BoxData, "box">;

/** Memoized, as React Flow asks of custom nodes: it re-renders them on every change to its store. */
export const BoxView = memo(function BoxView({ data, selected }: NodeProps<BoxNode>): React.JSX.Element {
  const ui = useUi();
  const b = data.box;
  const notes = ui.notesOf.get(b.id) ?? [];
  const gaps = ui.gapsOf.get(b.id) ?? [];
  const { shown, more } = shownNotes(notes);
  const faded = ui.trace && notes.every((n) => [...n.data, ...n.from].every((d) => ui.mark(d) === "faded"));
  const since = ui.since?.boxes.get(b.id);
  const cls = [
    "box",
    `k-${b.kind}`,
    b.open ? "is-open" : "is-closed",
    selected || ui.selectedBox === b.id ? "is-selected" : "",
    gaps.length > 0 ? "has-gap" : "",
    faded && !b.open ? "is-faded" : "",
    ui.changed?.boxes.has(b.id) ? "is-changed" : "",
    since ? `since-${since}` : "",
  ].join(" ");
  return (
    <div
      className={cls}
      onDoubleClick={(e) => {
        e.stopPropagation();
        if (b.children > 0) ui.toggle(b.id, !b.open);
      }}
    >
      <Handle type="target" position={Position.Left} />
      <Handle type="source" position={Position.Right} />
      <div className="box-head">
        <span className="box-label">{b.label}</span>
        {since && <span className="since-badge">{SINCE_BADGE[since]}</span>}
        {b.children > 0 && (
          <button
            className="box-toggle nodrag"
            onClick={(e) => {
              e.stopPropagation();
              ui.toggle(b.id, !b.open);
            }}
            aria-label={b.open ? `Close ${b.label}` : `Open ${b.label}`}
          >
            {b.open ? "Close" : "Open"}
          </button>
        )}
      </div>
      {b.kind === "usecase" && <div className="box-sub">use case · open to see its diagram</div>}
      {!b.open && countsFunctions(b.kind) && (
        <div className="box-sub">
          {b.functions} {b.functions === 1 ? "function" : "functions"}
        </div>
      )}
      {!b.open && shown.map((n, i) => <NoteLine key={i} n={n} />)}
      {!b.open && more > 0 && <div className="box-sub">+{more} more</div>}
      {!b.open &&
        gaps.slice(0, 2).map((g, i) => (
          <div key={i} className="gap-line">
            gap: {g}
          </div>
        ))}
    </div>
  );
});
