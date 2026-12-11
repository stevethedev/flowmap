import { MarkerType, ReactFlow, useEdgesState, useNodesState } from "@xyflow/react";
import { useEffect } from "react";
import { placeLabels, type Placed } from "../layout";
import { groupBy } from "../model/boxes";
import type { Selection } from "../model/selection";
import type { View, VisibleBox } from "../types";
import { BoxView, type BoxNode } from "./BoxView";
import { ExchangeEdge, type XEdge } from "./ExchangeEdge";

const nodeTypes = { box: BoxView };
const edgeTypes = { exchange: ExchangeEdge };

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

/** The diagram: React Flow owns the node and edge state (it measures them); a layout replaces them. */
export function Canvas({
  view,
  placed,
  onSelect,
  onMoveEnd,
}: {
  view: View;
  placed: ReadonlyMap<string, Placed>;
  /** Stable across renders: the edges hold it. */
  onSelect: (s: Selection) => void;
  onMoveEnd: () => void;
}): React.JSX.Element {
  const [nodes, setNodes, onNodesChange] = useNodesState<BoxNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<XEdge>([]);
  useEffect(() => {
    const labels = placeLabels(view, placed);
    setNodes(nodesOf(view, placed));
    setEdges(
      view.exchanges.map((x) => ({
        id: `x${x.id}`,
        source: x.asker,
        target: x.answerer,
        type: "exchange",
        data: {
          x,
          at: labels.get(x.id),
          onPick: (id: number): void => {
            onSelect({ kind: "exchange", id });
          },
        },
        markerEnd: { type: MarkerType.ArrowClosed, width: 16, height: 16 },
      })),
    );
  }, [view, placed, setNodes, setEdges, onSelect]);

  return (
    <ReactFlow<BoxNode, XEdge>
      nodes={nodes}
      edges={edges}
      onNodesChange={onNodesChange}
      onEdgesChange={onEdgesChange}
      nodeTypes={nodeTypes}
      edgeTypes={edgeTypes}
      nodesDraggable={false}
      nodesConnectable={false}
      elementsSelectable
      onNodeClick={(_, n) => {
        onSelect({ kind: "box", id: n.id });
      }}
      onEdgeClick={(_, e) => {
        if (e.data) onSelect({ kind: "exchange", id: e.data.x.id });
      }}
      onPaneClick={() => {
        onSelect(null);
      }}
      onMoveEnd={onMoveEnd}
      zoomOnDoubleClick={false}
      minZoom={0.05}
      maxZoom={2.5}
      proOptions={{ hideAttribution: true }}
    />
  );
}
