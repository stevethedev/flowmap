import { memo, useEffect, useRef, useState } from "react";
import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";
import type { Route } from "../layout";
import { roundedPath, type Link } from "../model/links";
import { strongest, type Mark } from "../model/selection";
import { plural, SINCE_BADGE, xkey, type ExchangeSince } from "../model/since";
import { edgeLabel, fmtSet, whenLabel } from "../model/text";
import { shownLevel } from "../model/zoom";
import { useZoomLevel } from "../hooks/useZoomLevel";
import { useFocus } from "../hooks/useHoverFocus";
import { lineState } from "../model/motion";
import type { Exchange } from "../types";
import { useUi } from "../ui";
import { DataSet } from "./DataSet";
import { Icon } from "./Icon";

export type LinkData = { link: Link; route: Route | undefined; onPick: (id: number) => void };
export type LinkEdgeType = Edge<LinkData, "link">;

/**
 * One row of a card: one exchange. The row is a button under its data, so a click anywhere
 * but on a datum selects the exchange, and a click on a datum traces it.
 */
export function Row({
  x,
  mark,
  since,
  changed,
  selected,
  commit,
  onPick,
}: {
  x: Exchange;
  mark: Mark;
  since: ExchangeSince | undefined;
  changed: boolean;
  selected: boolean;
  commit: string | undefined;
  onPick: (id: number) => void;
}): React.JSX.Element {
  const when = whenLabel(x.when);
  const cls = [
    "xrow",
    `m-${mark}`,
    x.when ? "is-cond" : "",
    changed ? "is-changed" : "",
    since ? `since-${since.change}` : "",
    selected ? "is-selected" : "",
  ];
  const was = since?.was;
  // A card keeps the size ELK gave it: +N selects the row, and the inspector lists the whole set.
  const pickRow = (): void => {
    onPick(x.id);
  };
  const said = `${edgeLabel(x.given, x.got).join(" ")}${x.when ? ` when ${x.when}` : ""}`;
  return (
    <div className={cls.join(" ")}>
      <button
        className="xrow-pick"
        aria-pressed={selected}
        aria-label={said}
        onClick={(e) => {
          // The card is a portal inside the line: a click would reach the line's handler too,
          // which selects the line's first exchange.
          e.stopPropagation();
          onPick(x.id);
        }}
        title={`${said}${commit && was ? `\nat ${commit}: ${edgeLabel(was.given, was.got).join(" ")}` : ""}`}
      />
      {since && <span className="since-badge">{SINCE_BADGE[since.change]}</span>}
      <span>
        <span className="kw">Exchange </span>
        <DataSet items={x.given} onRow={pickRow} />
      </span>
      <span>
        <span className="kw">For </span>
        <DataSet items={x.got} onRow={pickRow} />
      </span>
      {was && (
        <span className="since-was">
          was {fmtSet(was.given)} {fmtSet(was.got)}
        </span>
      )}
      {when && (
        <span className="when">
          <Icon name="when" />
          <span className="when-text">{when}</span>
        </span>
      )}
    </div>
  );
}

/**
 * Every exchange one box asks another: one line, routed around the boxes between, and one
 * card with a row per exchange. Memoized, as React Flow asks of custom edges.
 */
export const LinkEdge = memo(function LinkEdge(props: EdgeProps<LinkEdgeType>): React.JSX.Element | null {
  const ui = useUi();
  const zoomLevel = useZoomLevel();
  const focus = useFocus();
  // The pointer on the card: its line lights up.
  const [hot, setHot] = useState(false);
  // Selected by a click on a row or the line, by the pill, or by Enter on the focused line (Canvas passes that on).
  const selected = props.data?.link.exchanges.some((x) => x.id === ui.selectedExchange) ?? false;
  const card = useRef<HTMLDivElement>(null);
  // The pill hides once its pick shows the card's Detail: the focus goes on to the first row.
  const pickedByPill = useRef(false);
  const tracing = ui.trace !== null;
  // At Overview the rows show only while the card is selected or a trace runs. Escape in the card ends both
  // (Canvas lets the line go, the app ends the trace), which hides the rows: the focus goes back to the pill.
  const leftAtOverview = useRef(false);
  useEffect(() => {
    // An Escape counts for the first change after it only, so one that ended just one of the two moves nothing later.
    const leftByEscape = leftAtOverview.current;
    leftAtOverview.current = false;
    if (selected && pickedByPill.current) {
      pickedByPill.current = false;
      card.current?.querySelector<HTMLButtonElement>(".xrow-pick")?.focus();
    } else if (leftByEscape && !selected && !tracing) {
      card.current?.querySelector<HTMLButtonElement>(".xcount")?.focus();
    }
  }, [selected, tracing]);
  if (!props.data) return null;
  const { link, route, onPick } = props.data;
  const rows = link.exchanges.map((x) => ({
    x,
    mark: strongest(
      [...x.given, ...x.got].map((d) => ui.mark(d)),
      tracing,
    ),
    since: ui.since?.exchanges.get(xkey(x.asker, x.answerer, x.given, x.got)),
    changed: ui.changed?.exchanges.has(x.id) ?? false,
    selected: ui.selectedExchange === x.id,
  }));
  const mark = strongest(
    rows.map((r) => r.mark),
    tracing,
  );
  // Before ELK has routed it (or when one end holds the other), a curve end to end.
  const [curve, mx, my] = getBezierPath(props);
  const path = route ? roundedPath(route.points) : curve;
  const place = route?.card ?? null;
  const since = rows.some((r) => r.since) ? (rows.every((r) => r.since?.change === "added") ? "added" : "changed") : undefined;
  const inFocus = focus?.links.has(link.key) ?? false;
  const dimmed = focus !== null && !inFocus;
  const state = lineState({ mark, selected, hovered: hot || inFocus, since });
  const lineCls = [
    "xedge",
    `m-${mark}`,
    state.flows ? "is-flowing" : "",
    // Ink exactly when its arrowhead is: a selected or traced line stays blue under the pointer.
    state.arrow === "ink" ? "is-hot" : "",
    dimmed ? "is-dimmed" : "",
    // Dashed only when every exchange on it is conditional (Rule 8.6).
    rows.every((r) => r.x.when) ? "is-cond" : "",
    rows.some((r) => r.changed) ? "is-changed" : "",
    since ? `since-${since}` : "",
    selected ? "is-selected" : "",
  ];
  const at = place ? `translate(${place.x}px, ${place.y}px)` : `translate(-50%, -50%) translate(${mx}px, ${my}px)`;
  return (
    <>
      <BaseEdge path={path} markerEnd={`url(#fm-arrow-${state.arrow})`} className={lineCls.join(" ")} />
      <EdgeLabelRenderer>
        <div
          className={`xcard nodrag nopan m-${mark} lvl-${shownLevel(zoomLevel, { selected, mark })}${dimmed ? " is-dimmed" : ""}`}
          ref={card}
          style={{ transform: at, width: place?.w }}
          role="group"
          onKeyDown={(e) => {
            // The card is a portal inside the line: Enter or Space on one of its buttons would also
            // reach the line, which selects its first exchange before the button's own click.
            if ((e.key === "Enter" || e.key === " ") && e.target instanceof HTMLButtonElement) e.stopPropagation();
            if (e.key === "Escape") leftAtOverview.current = zoomLevel === "overview" && (selected || tracing);
          }}
          onMouseEnter={() => {
            setHot(true);
          }}
          onMouseLeave={() => {
            setHot(false);
          }}
        >
          {rows.map((r) => (
            <Row key={r.x.id} {...r} commit={ui.since?.commit.short} onPick={onPick} />
          ))}
          {/* At Overview the rows are hidden: the pill stands for them and selects the first. */}
          <button
            type="button"
            className="xcount"
            aria-label={`${plural(rows.length, "exchange", "exchanges")}, select`}
            onClick={(e) => {
              // As for a row: the card is a portal inside the line.
              e.stopPropagation();
              pickedByPill.current = true;
              const first = rows.at(0);
              if (first) onPick(first.x.id);
            }}
          >
            {rows.length}
          </button>
        </div>
      </EdgeLabelRenderer>
    </>
  );
});
