import { Panel, useReactFlow, useViewport } from "@xyflow/react";
import { motionMs } from "../model/motion";
import { Icon } from "./Icon";

/** The diagram's zoom limits, shared by the canvas and its controls. */
export const ZOOM = { min: 0.05, max: 2.5 } as const;

/** How long a zoom from the controls takes. */
const ZOOM_MS = 200;

/** Zoom out, zoom in, fit everything, and the zoom as a percentage, which goes back to 100%. */
export function ZoomControls({
  zoom,
  onOut,
  onIn,
  onFit,
  onReset,
}: {
  zoom: number;
  onOut: () => void;
  onIn: () => void;
  onFit: () => void;
  onReset: () => void;
}): React.JSX.Element {
  const percent = `${String(Math.round(zoom * 100))}%`;
  return (
    <div className="zoom" role="group" aria-label="Zoom">
      <button aria-label="Zoom out" title="Zoom out" disabled={zoom <= ZOOM.min} onClick={onOut}>
        <Icon name="minus" />
      </button>
      <button className="zoom-level" aria-label={`Zoom ${percent}, back to 100%`} title="Back to 100%" onClick={onReset}>
        {percent}
      </button>
      <button aria-label="Zoom in" title="Zoom in" disabled={zoom >= ZOOM.max} onClick={onIn}>
        <Icon name="plus" />
      </button>
      <button aria-label="Fit the diagram" title="Fit the diagram" onClick={onFit}>
        <Icon name="fit" />
      </button>
    </div>
  );
}

/** The zoom controls on the canvas, driving React Flow's camera. */
export function CanvasZoom(): React.JSX.Element {
  const flow = useReactFlow();
  const { zoom } = useViewport();
  // Read at each press: reduced motion may be turned on while nothing draws these controls again.
  const move = (): { duration: number } => ({ duration: motionMs(ZOOM_MS) });
  return (
    <Panel position="bottom-right">
      <ZoomControls
        zoom={zoom}
        onOut={() => void flow.zoomOut(move())}
        onIn={() => void flow.zoomIn(move())}
        onFit={() => void flow.fitView({ padding: 0.08, ...move() })}
        onReset={() => void flow.zoomTo(1, move())}
      />
    </Panel>
  );
}
