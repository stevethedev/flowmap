import { useReactFlow } from "@xyflow/react";
import { useCallback, useEffect, useRef } from "react";
import { backend } from "../backend";
import type { Selection } from "../model/selection";
import type { View } from "../types";

/** How long the view must stay still before it is saved. */
const QUIET_MS = 400;

/**
 * Remembers the view on screen (open boxes, camera, selection) a moment after it stops
 * changing (design: Persistence). Returns a function that asks for a save, for camera moves.
 * While `paused` (a suggestion tried, a teach previewed: not the use case's own diagram) nothing
 * is saved; the view on screen once it resumes is.
 */
export function useSaveView(view: View | null, open: readonly string[], sel: Selection, paused: boolean): () => void {
  const flow = useReactFlow();
  const timer = useRef<number | undefined>(undefined);
  const latest = useRef({ open, sel, paused });
  latest.current = { open, sel, paused };

  const saveSoon = useCallback(() => {
    window.clearTimeout(timer.current);
    if (latest.current.paused) return;
    timer.current = window.setTimeout(() => {
      if (latest.current.paused) return;
      const { x, y, zoom } = flow.getViewport();
      const { open: boxes, sel: selected } = latest.current;
      void backend
        .saveView({
          open: [...boxes],
          camera: JSON.stringify({ x, y, zoom }),
          selection: selected ? JSON.stringify(selected) : null,
        })
        .catch(() => {});
    }, QUIET_MS);
  }, [flow]);

  useEffect(() => {
    if (view) saveSoon();
  }, [open, sel, view, paused, saveSoon]);
  return saveSoon;
}
