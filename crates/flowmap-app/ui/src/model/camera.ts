import { absolute, type Placed } from "../layout";
import type { View } from "../types";
import type { Camera } from "./saved";

/** Below this zoom text is too small to read. */
export const MIN_READABLE = 0.5;
/** The most a box chosen by opening or searching is zoomed to. */
export const MAX_FOCUS = 1.1;
/** How much of the stage a fitted view fills. */
const FILL = 0.92;
/** The margin left of a view shown at the readable minimum. */
const LEFT_MARGIN = 16;

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** The box `focus` in absolute coordinates, or every top-level box when there is no focus. */
export function focusRect(view: View, placed: ReadonlyMap<string, Placed>, focus: string | null): Rect {
  const abs = absolute(view, placed);
  const p = focus ? abs.get(focus) : undefined;
  if (p) return { x: p.x, y: p.y, width: p.w, height: p.h };
  const tops = view.boxes.filter((b) => !b.parent).flatMap((b) => placed.get(b.id) ?? []);
  const x0 = Math.min(...tops.map((t) => t.x));
  const y0 = Math.min(...tops.map((t) => t.y));
  const x1 = Math.max(...tops.map((t) => t.x + t.w));
  const y1 = Math.max(...tops.map((t) => t.y + t.h));
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
}

/** How to show `rect`: a camera to move to, or fit it to the stage. */
export type Shot = { readonly camera: Camera } | { readonly fit: Rect };

/**
 * Text stays readable: one small focused box is shown at a comfortable size, centred, not blown
 * up to fill; anything that would show below half size shows its left (where the asking starts)
 * at half size instead.
 */
export function shotOf(rect: Rect, stage: { readonly width: number; readonly height: number } | null, focused: boolean): Shot {
  if (!stage) return { fit: rect };
  const fit = Math.min(stage.width / rect.width, stage.height / rect.height) * FILL;
  const centreY = (z: number): number => rect.y + rect.height / 2 - stage.height / 2 / z;
  if (focused && fit > MAX_FOCUS) {
    const z = MAX_FOCUS;
    const x = rect.x + rect.width / 2 - stage.width / 2 / z;
    return { camera: { x: -x * z, y: -centreY(z) * z, zoom: z } };
  }
  if (fit < MIN_READABLE) {
    const z = MIN_READABLE;
    return { camera: { x: -(rect.x - LEFT_MARGIN) * z, y: -centreY(z) * z, zoom: z } };
  }
  return { fit: rect };
}
