import { useId, useRef } from "react";
import { PANEL, widthForDrag, widthForKey } from "../model/panel";

/**
 * The side panel, resizable by its left edge: a WAI-ARIA window splitter that drags with the
 * pointer and moves with the arrow keys, Home and End.
 */
export function SidePanel({
  width,
  onWidth,
  children,
}: {
  width: number;
  onWidth: (w: number) => void;
  children: React.ReactNode;
}): React.JSX.Element {
  const id = useId();
  const drag = useRef<{ width: number; x: number } | null>(null);
  return (
    <div className="side" style={{ width }}>
      <div
        className="side-handle"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the side panel"
        aria-controls={id}
        aria-valuemin={PANEL.min}
        aria-valuemax={PANEL.max}
        aria-valuenow={width}
        tabIndex={0}
        onKeyDown={(e) => {
          const to = widthForKey(width, e.key);
          if (to === null) return;
          e.preventDefault();
          onWidth(to);
        }}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { width, x: e.clientX };
        }}
        onPointerMove={(e) => {
          if (drag.current) onWidth(widthForDrag(drag.current.width, drag.current.x, e.clientX));
        }}
        onPointerUp={() => {
          drag.current = null;
        }}
        onPointerCancel={() => {
          drag.current = null;
        }}
      />
      <div className="side-body" id={id}>
        {children}
      </div>
    </div>
  );
}
