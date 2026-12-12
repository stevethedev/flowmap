import { useEffect, useId, useRef, useState } from "react";
import { PANEL, shownWidth, widthForDrag, widthForKey } from "../model/panel";

/** The window's width, kept up to date as it resizes. */
function useWindowWidth(): number {
  const [w, setW] = useState(window.innerWidth);
  useEffect(() => {
    const onResize = (): void => {
      setW(window.innerWidth);
    };
    window.addEventListener("resize", onResize);
    return (): void => {
      window.removeEventListener("resize", onResize);
    };
  }, []);
  return w;
}

/**
 * The side panel, resizable by its left edge: a WAI-ARIA window splitter that drags with the
 * pointer and moves with the arrow keys, Home and End. However wide it was saved, it shows at
 * what leaves the canvas room (`shownWidth`), and resizes from there; the saved width comes back
 * when the window widens.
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
  const room = useWindowWidth();
  const shown = shownWidth(width, room);
  // What is saved is what shows: a narrow window never raises the width kept for a wider one.
  const save = (w: number): void => {
    onWidth(shownWidth(w, room));
  };
  return (
    <div className="side" style={{ width: shown }}>
      <div
        className="side-handle"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the side panel"
        aria-controls={id}
        aria-valuemin={PANEL.min}
        aria-valuemax={shownWidth(PANEL.max, room)}
        aria-valuenow={shown}
        tabIndex={0}
        onKeyDown={(e) => {
          const to = widthForKey(shown, e.key);
          if (to === null) return;
          e.preventDefault();
          save(to);
        }}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { width: shown, x: e.clientX };
        }}
        onPointerMove={(e) => {
          if (drag.current) save(widthForDrag(drag.current.width, drag.current.x, e.clientX));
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
