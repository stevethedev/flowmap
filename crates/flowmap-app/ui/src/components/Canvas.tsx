import { Background, BackgroundVariant, EdgeChangeset, MiniMap, ReactFlow, useEdgesState, useNodesState } from "@xyflow/react";
import { useEffect, useRef, useState } from "react";
import type { Placed, Route } from "../layout";
import { groupBy } from "../model/boxes";
import { linksOf } from "../model/links";
import { GLIDE_MS, motionMs, shouldGlide, type Arrow, type Shown } from "../model/motion";
import { showsMinimap } from "../model/zoom";
import { FocusContext, useHoverFocus } from "../hooks/useHoverFocus";
import { useZoomLevel } from "../hooks/useZoomLevel";
import { isPickClick } from "../model/groups";
import { escapeLetsGoOfLine, exchangePickedBy, type Selection } from "../model/selection";
import type { View, VisibleBox } from "../types";
import { BoxView, type BoxNode } from "./BoxView";
import { LinkEdge, type LinkEdgeType } from "./LinkEdge";
import { CanvasZoom, ZOOM } from "./ZoomControls";

const nodeTypes = { box: BoxView };
const edgeTypes = { link: LinkEdge };

/** React Flow's nodes for a layout: parents before children, as React Flow needs. */
function nodesOf(view: View, placed: ReadonlyMap<string, Placed>): BoxNode[] {
  const kids = groupBy(view.boxes, (b) => b.parent);
  const out: BoxNode[] = [];
  const add = (b: VisibleBox): void => {
    const p = placed.get(b.id);
    if (!p) return;
    out.push({
      id: b.id,
      type: "box",
      position: { x: p.x, y: p.y },
      parentId: b.parent ?? undefined,
      data: { box: b },
      style: { width: p.w, height: p.h },
      draggable: false,
      connectable: false,
    });
    for (const c of kids.get(b.id) ?? []) add(c);
  };
  for (const b of kids.get(null) ?? []) add(b);
  return out;
}

const ARROWS: readonly Arrow[] = ["edge", "ink", "select", "add", "amber"];

/** The lines' arrowheads, one per state colour: a marker takes its colour from where it is defined, not from its line. */
function ArrowMarkers(): React.JSX.Element {
  return (
    <svg className="arrow-markers" width="0" height="0" aria-hidden="true" focusable="false">
      <defs>
        {ARROWS.map((a) => (
          <marker
            key={a}
            id={`fm-arrow-${a}`}
            viewBox="0 0 10 10"
            refX="9"
            refY="5"
            markerWidth="10"
            markerHeight="10"
            markerUnits="userSpaceOnUse"
            orient="auto-start-reverse"
          >
            <path className={`arrow-${a}`} d="M0 0.5 10 5 0 9.5Z" />
          </marker>
        ))}
      </defs>
    </svg>
  );
}

/** At Overview on a large view, a map of the whole diagram: drag it to pan, scroll it to zoom. */
function OverviewMap({ boxes }: { boxes: number }): React.JSX.Element | null {
  const level = useZoomLevel();
  if (!showsMinimap(boxes, level)) return null;
  return (
    <MiniMap<BoxNode>
      position="top-right"
      pannable
      zoomable
      ariaLabel="Map of the diagram"
      nodeClassName={(n) => `mm-${n.data.box.kind}`}
      nodeBorderRadius={2}
    />
  );
}

/** The diagram: React Flow owns the node and edge state (it measures them); a layout replaces them. */
export function Canvas({
  view,
  scope,
  placed,
  routes,
  onSelect,
  onPick,
  onMoveEnd,
}: {
  view: View;
  /** The use case shown: a new one snaps rather than glides. */
  scope: string;
  placed: ReadonlyMap<string, Placed>;
  /** By link key, from the same layout as `placed`. */
  routes: ReadonlyMap<string, Route>;
  /** Stable across renders: the edges hold it. */
  onSelect: (s: Selection) => void;
  /** A box Shift-, Cmd- or Ctrl-clicked, picked for a group (design: Groups); without it such a click selects. */
  onPick?: ((id: string) => void) | undefined;
  onMoveEnd: () => void;
}): React.JSX.Element {
  // The zoom as a CSS variable, for what Overview draws at a fixed size on screen; set on the
  // element directly, since a React render per zoom step would redraw the whole diagram.
  const root = useRef<HTMLDivElement>(null);
  const [nodes, setNodes, onNodesChange] = useNodesState<BoxNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<LinkEdgeType>([]);
  const hover = useHoverFocus(view);
  // Opening or closing a box glides the boxes; the lines wait, hidden, and fade back in.
  const [gliding, setGliding] = useState(false);
  const shown = useRef<Shown>({ scope, boxes: new Map() });
  // The use case changes before its view arrives: the glide reads it when the view does.
  const scopeNow = useRef(scope);
  useEffect(() => {
    scopeNow.current = scope;
  }, [scope]);
  useEffect(() => {
    const now: Shown = {
      scope: scopeNow.current,
      boxes: new Map(view.boxes.filter((b) => placed.has(b.id)).map((b) => [b.id, b.open])),
    };
    const glide = shouldGlide(shown.current, now) && motionMs(GLIDE_MS) > 0;
    shown.current = now;
    setGliding(glide);
    if (!glide) return undefined;
    const t = window.setTimeout(() => {
      setGliding(false);
    }, GLIDE_MS);
    return (): void => {
      window.clearTimeout(t);
    };
  }, [view, placed]);
  useEffect(() => {
    const onPick = (id: number): void => {
      onSelect({ kind: "exchange", id });
    };
    setNodes(nodesOf(view, placed));
    setEdges(
      linksOf(view).map((link) => ({
        id: link.key,
        source: link.asker,
        target: link.answerer,
        type: "link",
        data: { link, route: routes.get(link.key), onPick },
      })),
    );
  }, [view, placed, routes, setNodes, setEdges, onSelect]);

  return (
    <FocusContext.Provider value={hover.focus}>
      <ReactFlow<BoxNode, LinkEdgeType>
        ref={root}
        className={gliding ? "is-gliding" : undefined}
        onKeyDown={(e) => {
          if (escapeLetsGoOfLine(e.key, e.target)) onSelect(null);
        }}
        onNodeMouseEnter={(_, n) => {
          // An open box is a frame around others, often most of the canvas: resting on it focuses nothing.
          if (n.data.box.open) hover.leave();
          else hover.enter(n.id);
        }}
        onNodeMouseLeave={hover.leave}
        onMove={(_, v) => {
          root.current?.style.setProperty("--zoom", String(v.zoom));
        }}
        nodes={nodes}
        edges={edges}
        onNodesChange={onNodesChange}
        onEdgesChange={(changes) => {
          const picked = exchangePickedBy(changes, (line) => edges.find((e) => e.id === line)?.data?.link.exchanges[0]?.id);
          if (picked !== null) onSelect({ kind: "exchange", id: picked });
          onEdgesChange(new EdgeChangeset(changes.toArray().filter((c) => c.type !== "select")));
        }}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        nodesDraggable={false}
        nodesConnectable={false}
        elementsSelectable
        // The app picks boxes itself: React Flow's own multi-selection would mark boxes the app does not know of.
        multiSelectionKeyCode={null}
        selectionKeyCode={null}
        onNodeClick={(e, n) => {
          if (onPick && isPickClick(e)) onPick(n.id);
          else onSelect({ kind: "box", id: n.id });
        }}
        onEdgeClick={(_, e) => {
          // The line selects its first exchange; each row of its card selects its own.
          if (e.data) onSelect({ kind: "exchange", id: e.data.link.exchanges[0].id });
        }}
        onPaneClick={() => {
          onSelect(null);
        }}
        onMoveEnd={onMoveEnd}
        zoomOnDoubleClick={false}
        minZoom={ZOOM.min}
        maxZoom={ZOOM.max}
        proOptions={{ hideAttribution: true }}
      >
        <Background variant={BackgroundVariant.Dots} gap={20} size={2} color="var(--line)" />
        <CanvasZoom />
        <OverviewMap boxes={view.boxes.length} />
        <ArrowMarkers />
      </ReactFlow>
    </FocusContext.Provider>
  );
}
