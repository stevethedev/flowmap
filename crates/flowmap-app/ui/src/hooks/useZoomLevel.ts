import { useViewportStore } from "@xyflow/react";
import { levelOf, type Level } from "../model/zoom";

/** The zoom's level. A string, so a box or a card re-renders only when the level changes, not on every zoom step. */
export function useZoomLevel(): Level {
  return useViewportStore((s) => levelOf(s.transform[2]));
}
