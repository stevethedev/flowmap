import { Background, BackgroundVariant, EdgeChangeset, MarkerType, MiniMap, ReactFlow, useEdgesState, useNodesState } from "@xyflow/react";
import { useEffect, useRef } from "react";
import type { Placed, Route } from "../layout";
import { groupBy } from "../model/boxes";
import { linksOf } from "../model/links";
import { showsMinimap } from "../model/zoom";
import { useZoomLevel } from "../hooks/useZoomLevel";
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
  placed,
  routes,
  onSelect,
  onMoveEnd,
}: {
  view: View;
  placed: ReadonlyMap<string, Placed>;
  /** By link key, from the same layout as `placed`. */
  routes: ReadonlyMap<string, Route>;
  /** Stable across renders: the edges hold it. */
  onSelect: (s: Selection) => void;
  onMoveEnd: () => void;
}): React.JSX.Element {
  // The zoom as a CSS variable, for what Overview draws at a fixed size on screen; set on the
  // element directly, since a React render per zoom step would redraw the whole diagram.
  const root = useRef<HTMLDivElement>(null);
  const [nodes, setNodes, onNodesChange] = useNodesState<BoxNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<LinkEdgeType>([]);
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
        markerEnd: { type: MarkerType.ArrowClosed, width: 16, height: 16 },
      })),
    );
  }, [view, placed, routes, setNodes, setEdges, onSelect]);

  return (
    <ReactFlow<BoxNode, LinkEdgeType>
      ref={root}
      onKeyDown={(e) => {
        if (escapeLetsGoOfLine(e.key, e.target)) onSelect(null);
      }}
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
      onNodeClick={(_, n) => {
        onSelect({ kind: "box", id: n.id });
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
    </ReactFlow>
  );
}
