import type { Exchange, View, VisibleBox } from "../types";
import { groupBy } from "./boxes";

/** One row of the outline: a box, or an exchange under the box that asks. */
export type Row =
  | { readonly kind: "box"; readonly key: string; readonly level: number; readonly box: VisibleBox; readonly parent: string | null }
  | { readonly kind: "exchange"; readonly key: string; readonly level: number; readonly x: Exchange; readonly parent: string };

/** Actors first, then the rest, each in label order. */
const byActorThenLabel = (a: VisibleBox, b: VisibleBox): number =>
  Number(b.kind === "actor") - Number(a.kind === "actor") || a.label.localeCompare(b.label);

/** The diagram's boxes and exchanges as a tree (design: Edge cases, Accessibility). */
export function outlineRows(view: View): Row[] {
  const kids = groupBy(view.boxes, (b) => b.parent);
  const asks = groupBy(view.exchanges, (x) => x.asker);
  const rows: Row[] = [];
  const walk = (parent: string | null, level: number): void => {
    for (const box of [...(kids.get(parent) ?? [])].sort(byActorThenLabel)) {
      rows.push({ kind: "box", key: `b:${box.id}`, level, box, parent });
      if (box.open) walk(box.id, level + 1);
      for (const x of asks.get(box.id) ?? []) rows.push({ kind: "exchange", key: `x:${x.id}`, level: level + 1, x, parent: box.id });
    }
  };
  walk(null, 1);
  return rows;
}

/** What a key does in the outline, given the focused row `at`; null for a key it leaves alone. */
export type OutlineMove =
  { readonly to: number } | { readonly toggle: string; readonly opening: boolean } | { readonly select: Row } | null;

/** The WAI-ARIA tree keys: Up, Down, Home, End move; Right opens or steps in; Left closes or steps out; Enter and Space select. */
export function outlineKey(rows: readonly Row[], at: number, key: string): OutlineMove {
  const r = rows.at(at);
  if (!r) return null;
  switch (key) {
    case "ArrowDown":
      return { to: Math.min(rows.length - 1, at + 1) };
    case "ArrowUp":
      return { to: Math.max(0, at - 1) };
    case "Home":
      return { to: 0 };
    case "End":
      return { to: rows.length - 1 };
    case "ArrowRight":
      if (r.kind === "box" && r.box.children > 0 && !r.box.open) return { toggle: r.box.id, opening: true };
      if (r.kind === "box" && r.box.open) return { to: Math.min(rows.length - 1, at + 1) };
      return { to: at };
    case "ArrowLeft":
      if (r.kind === "box" && r.box.open) return { toggle: r.box.id, opening: false };
      if (r.parent)
        return {
          to: Math.max(
            0,
            rows.findIndex((p) => p.kind === "box" && p.box.id === r.parent),
          ),
        };
      return { to: at };
    case "Enter":
    case " ":
      return { select: r };
    default:
      return null;
  }
}
