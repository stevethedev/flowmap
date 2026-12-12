// One line per pair of boxes: every exchange one box asks another is a row on that line's card.
import type { Exchange, View } from "../types";
import { edgeLabel, whenLabel } from "./text";

export interface Link {
  /** Unique to the asker and answerer, in either order of ids. */
  readonly key: string;
  readonly asker: string;
  readonly answerer: string;
  /** In the view's order; never empty. */
  readonly exchanges: readonly [Exchange, ...Exchange[]];
}

export function linkKey(asker: string, answerer: string): string {
  return JSON.stringify([asker, answerer]);
}

/** The view's exchanges grouped by asker and answerer, sorted by key so every layout is the same. */
export function linksOf(view: Pick<View, "exchanges">): Link[] {
  const byKey = new Map<string, Link>();
  for (const x of view.exchanges) {
    const key = linkKey(x.asker, x.answerer);
    const had = byKey.get(key);
    byKey.set(key, had ? { ...had, exchanges: [...had.exchanges, x] } : { key, asker: x.asker, answerer: x.answerer, exchanges: [x] });
  }
  return [...byKey.values()].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}

/** The lines of one exchange's row: what it gives, what it gets back, and when, if it is conditional. */
export function rowLines(x: Exchange): string[] {
  const when = whenLabel(x.when);
  return when ? [...edgeLabel(x.given, x.got), when] : edgeLabel(x.given, x.got);
}

/** A card's metrics, in px. `.xcard` and `.xrow` in diagram.css draw to these. */
export const CARD = {
  /** One character of the 11px monospace font. */
  char: 6.7,
  line: 14,
  /** A row's padding: left and right, and top and bottom together. */
  padX: 6,
  padY: 6,
  /** The mark at a row's left, dashed when the exchange is conditional. */
  mark: 2,
  /** What a datum's chip adds to its text: 2px each side. */
  chip: 4,
  /** The border round the card. */
  border: 1,
  maxW: 300,
} as const;

/** How many chips a set draws: one per datum shown (`fmtSet` shows three), none for ∅. */
const chipsOf = (items: readonly string[]): number => Math.min(items.length, 3);

/** How wide each line of an exchange's row draws: its text, and its data's chips. */
function lineWidths(x: Exchange): number[] {
  const [given, got, when] = rowLines(x);
  const at = (text: string | undefined, chips: number): number => (text ?? "").length * CARD.char + chips * CARD.chip;
  const widths = [at(given, chipsOf(x.given)), at(got, chipsOf(x.got))];
  return when ? [...widths, at(when, 0)] : widths;
}

/** How big a link's card draws: one row per exchange, rows separated by a 1px rule. */
export function cardSize(link: Link): { w: number; h: number } {
  const rows = link.exchanges.map(lineWidths);
  const inner = Math.ceil(Math.max(...rows.flat()));
  const w = Math.min(CARD.maxW, inner + CARD.mark + 2 * CARD.padX + 2 * CARD.border);
  const h = rows.reduce((sum, lines) => sum + lines.length * CARD.line + CARD.padY, 0) + (rows.length - 1) + 2 * CARD.border;
  return { w, h };
}

export interface Point {
  readonly x: number;
  readonly y: number;
}

/** An SVG path through `points` with each corner rounded by up to `r`, no more than half of either side. */
export function roundedPath(points: readonly Point[], r = 8): string {
  if (points.length === 0) return "";
  const out = [`M${points[0].x},${points[0].y}`];
  for (let i = 1; i < points.length; i++) {
    const p = points[i];
    if (i === points.length - 1) {
      out.push(`L${p.x},${p.y}`);
      continue;
    }
    const prev = points[i - 1];
    const next = points[i + 1];
    const inLen = Math.hypot(p.x - prev.x, p.y - prev.y);
    const outLen = Math.hypot(next.x - p.x, next.y - p.y);
    const k = Math.min(r, inLen / 2, outLen / 2);
    if (k <= 0) {
      out.push(`L${p.x},${p.y}`);
      continue;
    }
    const a = { x: p.x - ((p.x - prev.x) / inLen) * k, y: p.y - ((p.y - prev.y) / inLen) * k };
    const b = { x: p.x + ((next.x - p.x) / outLen) * k, y: p.y + ((next.y - p.y) / outLen) * k };
    out.push(`L${a.x},${a.y}`, `Q${p.x},${p.y} ${b.x},${b.y}`);
  }
  return out.join(" ");
}
