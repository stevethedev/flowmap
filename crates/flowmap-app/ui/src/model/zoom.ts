// Semantic zoom (design: Visual design, Cards, zoom and motion): what a box or a card shows at each zoom.
// The layout never changes with zoom; a level only hides parts of what is drawn.
import type { Mark } from "./selection";

/** Overview: glyph and title. Reading: data chips only. Detail: everything. */
export type Level = "overview" | "reading" | "detail";

/** Where each level starts: Reading from 0.45, Detail above 0.9. */
export const LEVELS = { reading: 0.45, detail: 0.9 } as const;

export function levelOf(zoom: number): Level {
  if (zoom < LEVELS.reading) return "overview";
  if (zoom <= LEVELS.detail) return "reading";
  return "detail";
}

/** An item selected, or on the traced datum's path, always shows Detail. */
export function shownLevel(level: Level, item: { readonly selected: boolean; readonly mark: Mark }): Level {
  return item.selected || item.mark === "datum" || item.mark === "path" ? "detail" : level;
}

/** A view with this many boxes is large: at Overview, it gets a minimap. */
export const MINIMAP_BOXES = 40;

export function showsMinimap(boxes: number, level: Level): boolean {
  return level === "overview" && boxes >= MINIMAP_BOXES;
}
