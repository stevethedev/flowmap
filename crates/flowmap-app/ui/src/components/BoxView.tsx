import { memo } from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import { shownNotes } from "../layout";
import { countsFunctions } from "../model/boxes";
import { glyphOf, KIND_NAME } from "../model/glyphs";
import { strongest } from "../model/selection";
import { plural, SINCE_BADGE } from "../model/since";
import { shownLevel } from "../model/zoom";
import { useZoomLevel } from "../hooks/useZoomLevel";
import { useFocus } from "../hooks/useHoverFocus";
import type { VisibleBox } from "../types";
import { useUi } from "../ui";
import { NoteLine } from "./DataSet";
import { Glyph } from "./Glyph";

export type BoxData = { box: VisibleBox };
export type BoxNode = Node<BoxData, "box">;

/** Memoized, as React Flow asks of custom nodes: it re-renders them on every change to its store. */
export const BoxView = memo(function BoxView({ data, selected }: NodeProps<BoxNode>): React.JSX.Element {
  const ui = useUi();
  const zoomLevel = useZoomLevel();
  const focus = useFocus();
  const b = data.box;
  const notes = ui.notesOf.get(b.id) ?? [];
  const gaps = ui.gapsOf.get(b.id) ?? [];
  const { shown, more } = shownNotes(notes);
  // What the box touches: its annotations, and the data its lines carry, which it may pass on unannotated.
  const touched = [...notes.flatMap((n) => [...n.data, ...n.from]), ...(ui.linesOf.get(b.id) ?? [])];
  const faded = ui.trace && touched.every((d) => ui.mark(d) === "faded");
  const since = ui.since?.boxes.get(b.id);
  const unknown = ui.unknownOf.get(b.id) ?? 0;
  const glyph = glyphOf(b);
  const isSelected = selected || ui.selectedBox === b.id;
  const mark = strongest(
    touched.map((d) => ui.mark(d)),
    ui.trace !== null,
  );
  const cls = [
    "box",
    `k-${b.kind}`,
    `lvl-${shownLevel(zoomLevel, { selected: isSelected, mark })}`,
    b.open ? "is-open" : "is-closed",
    isSelected ? "is-selected" : "",
    ui.pickedBoxes.has(b.id) ? "is-picked" : "",
    focus && !focus.boxes.has(b.id) ? "is-dimmed" : "",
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
      {gaps.length > 0 && !b.open && (
        <span className="gap-mark">
          <span className="sr-only">{plural(gaps.length, "gap", "gaps")}</span>
        </span>
      )}
      {b.kind === "store" && glyph && (
        <div className="box-comp">
          <Glyph name={glyph} />
        </div>
      )}
      <div className="box-main">
        <div className="box-head">
          {b.kind !== "store" && glyph && <Glyph name={glyph} />}
          <span className="box-label">
            <span className="sr-only">{KIND_NAME[b.kind]} </span>
            {b.label}
          </span>
          {since && <span className={since === "inside" ? "since-badge inside" : "since-badge"}>{SINCE_BADGE[since]}</span>}
          {unknown > 0 && (
            <span
              className="unknown-mark"
              title={`${plural(unknown, "call", "calls")} Flowmap cannot see into: Diagnostics lists them to teach`}
            >
              <span aria-hidden="true">?</span>
              <span className="sr-only">{plural(unknown, "call", "calls")} Flowmap cannot see into</span>
            </span>
          )}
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
        {!b.open && (
          <div className="box-rows">
            {b.kind === "usecase" && <div className="box-sub">use case · open to see its diagram</div>}
            {countsFunctions(b.kind) && (
              <div className="box-sub">
                {b.functions} {b.functions === 1 ? "function" : "functions"}
              </div>
            )}
            {shown.map((n, i) => (
              <NoteLine key={i} n={n} />
            ))}
            {more > 0 && <div className="box-sub">+{more} more</div>}
            {gaps.slice(0, 2).map((g, i) => (
              <div key={i} className="gap-line">
                gap: {g}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
});
