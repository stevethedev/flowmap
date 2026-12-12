// Motion and hover (design: Visual design, Cards, zoom and motion).
import { groupBy } from "./boxes";
import { linkKey } from "./links";
import type { Mark } from "./selection";
import type { View } from "../types";

/** How long a box rests under the pointer before the rest of the view dims. */
export const HOVER_MS = 150;

/** How long boxes glide when one opens or closes; the camera moves in the same window. */
export const GLIDE_MS = 220;

/** What stays bright while a box is hovered: the box, its lines, the boxes at their other ends, and their containers. */
export interface Focus {
  readonly boxes: ReadonlySet<string>;
  /** By `linkKey`. */
  readonly links: ReadonlySet<string>;
}

/** The focus of a hovered box. An open box counts its insides as itself. */
export function focusOf(view: Pick<View, "boxes" | "exchanges">, hovered: string): Focus {
  const kids = groupBy(view.boxes, (b) => b.parent);
  const parentOf = new Map(view.boxes.map((b) => [b.id, b.parent]));
  const inside = new Set<string>();
  const walk = (id: string): void => {
    inside.add(id);
    for (const c of kids.get(id) ?? []) walk(c.id);
  };
  walk(hovered);
  const links = new Set<string>();
  const boxes = new Set(inside);
  for (const x of view.exchanges) {
    if (!inside.has(x.asker) && !inside.has(x.answerer)) continue;
    links.add(linkKey(x.asker, x.answerer));
    boxes.add(x.asker);
    boxes.add(x.answerer);
  }
  for (const id of [...boxes]) {
    for (let up = parentOf.get(id); up; up = parentOf.get(up)) boxes.add(up);
  }
  return { boxes, links };
}

/** What a layout showed: its use case, and each box shown with whether it is open. */
export interface Shown {
  readonly scope: string;
  readonly boxes: ReadonlyMap<string, boolean>;
}

/**
 * Glide only when, in one use case, a box shown before and after opened or closed. Not on a first
 * layout, a save that keeps the boxes, or another use case, even one sharing some of them: those
 * snap, so their lines never hide.
 */
export function shouldGlide(before: Shown, after: Shown): boolean {
  if (before.scope !== after.scope) return false;
  return [...after.boxes].some(([id, open]) => {
    const was = before.boxes.get(id);
    return was !== undefined && was !== open;
  });
}

/** Whether the person asked for reduced motion. Where the window cannot say, motion is welcome. */
export function reducedMotion(): boolean {
  const media: unknown = Reflect.get(globalThis, "matchMedia");
  return typeof media === "function" && globalThis.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** A duration, or 0 with reduced motion: everything snaps. */
export function motionMs(ms: number): number {
  return reducedMotion() ? 0 : ms;
}

/** The colour of a line's arrowhead: a marker in Canvas's `ArrowMarkers`. */
export type Arrow = "edge" | "ink" | "select" | "add" | "amber";

/**
 * A line flows (moving dashes) only while it is traced, selected or hovered, and its arrowhead
 * takes the state colour: blue for the traced datum or the selection, ink for the traced path or
 * a hover, then a comparison's green or amber.
 */
export function lineState(line: {
  readonly mark: Mark;
  readonly selected: boolean;
  readonly hovered: boolean;
  readonly since: "added" | "changed" | undefined;
}): { arrow: Arrow; flows: boolean } {
  if (line.mark === "datum" || line.selected) return { arrow: "select", flows: true };
  if (line.mark === "path" || line.hovered) return { arrow: "ink", flows: true };
  if (line.since === "added") return { arrow: "add", flows: false };
  if (line.since === "changed") return { arrow: "amber", flows: false };
  return { arrow: "edge", flows: false };
}
