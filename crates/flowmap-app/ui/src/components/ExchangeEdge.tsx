import { memo } from "react";
import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";
import { edgeLabel, fmtSet, whenLabel } from "../layout";
import { strongest } from "../model/selection";
import { SINCE_BADGE, xkey } from "../model/since";
import type { Exchange } from "../types";
import { useUi } from "../ui";

export type XData = { x: Exchange; onPick: (id: number) => void; at?: { x: number; y: number } };
export type XEdge = Edge<XData, "exchange">;

/** Memoized, as React Flow asks of custom edges: it re-renders them on every change to its store. */
export const ExchangeEdge = memo(function ExchangeEdge(props: EdgeProps<XEdge>): React.JSX.Element | null {
  const ui = useUi();
  if (!props.data) return null;
  const { x, onPick, at } = props.data;
  const [path, mx, my] = getBezierPath(props);
  // Placed apart from the other labels; a short dashed tie when it moved off its line.
  const lx = at?.x ?? mx;
  const ly = at?.y ?? my;
  const tied = Math.abs(ly - my) > 18;
  const mark = strongest(
    [...x.given, ...x.got].map((d) => ui.mark(d)),
    ui.trace !== null,
  );
  const [a, b] = edgeLabel(x.given, x.got);
  const when = whenLabel(x.when);
  const cond = x.when ? "is-cond" : "";
  const fresh = ui.changed?.exchanges.has(x.id) ? "is-changed" : "";
  const compared = ui.since;
  const was = compared?.exchanges.get(xkey(x.asker, x.answerer, x.given, x.got));
  const since = was ? `since-${was.change}` : "";
  return (
    <>
      <BaseEdge
        path={path}
        markerEnd={props.markerEnd}
        className={`xedge m-${mark} ${cond} ${fresh} ${since} ${props.selected ? "is-selected" : ""}`}
      />
      {tied && <path d={`M${mx},${my} L${lx},${ly}`} className={`xtie m-${mark}`} />}
      <EdgeLabelRenderer>
        <button
          className={`xlabel nodrag nopan m-${mark} ${fresh} ${since} ${props.selected ? "is-selected" : ""}`}
          style={{ transform: `translate(-50%, -50%) translate(${lx}px, ${ly}px)` }}
          onClick={() => {
            onPick(x.id);
          }}
          title={`${a} ${b}${x.when ? ` when ${x.when}` : ""}${
            compared && was?.was ? `\nat ${compared.commit.short}: ${edgeLabel(was.was.given, was.was.got).join(" ")}` : ""
          }`}
        >
          {was && <span className="since-badge">{SINCE_BADGE[was.change]}</span>}
          <span>{a}</span>
          <span>{b}</span>
          {was?.was && (
            <span className="since-was">
              was {fmtSet(was.was.given)} {fmtSet(was.was.got)}
            </span>
          )}
          {when && <span className="when">{when}</span>}
        </button>
      </EdgeLabelRenderer>
    </>
  );
});
