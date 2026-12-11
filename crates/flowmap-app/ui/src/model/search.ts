import type { Hit, VisibleBox } from "../types";

/** At most this many hits come back from a search of the boxes on screen. */
const MAX_HITS = 30;

/**
 * Boxes whose labels hold `query`, case-blind, those that start with it first. The system view
 * searches its own boxes this way, since all of them are on screen; a use case asks Rust.
 */
export function searchBoxes(boxes: readonly VisibleBox[], query: string): Hit[] {
  const q = query.trim().toLowerCase();
  const startsWith = (b: VisibleBox): boolean => b.label.toLowerCase().startsWith(q);
  return boxes
    .filter((b) => b.label.toLowerCase().includes(q))
    .sort((a, b) => Number(!startsWith(a)) - Number(!startsWith(b)))
    .slice(0, MAX_HITS)
    .map((b) => ({ kind: "box", box: b.id, label: b.label, detail: b.parent ?? "", datum: null }));
}
