// Layered layout with nested boxes (design: Web worker). ELK runs in its own worker so a
// large view never blocks the window.
import ELK, { type ElkExtendedEdge, type ElkNode } from "elkjs/lib/elk-api.js";
import workerUrl from "elkjs/lib/elk-worker.min.js?url";
import type { Exchange, Note, View, VisibleBox } from "./types";

// Made on the first layout: ELK starts its worker when constructed, and the pure helpers
// below are also used where there is no worker (the tests).
let elk: InstanceType<typeof ELK> | undefined;
const ROOT = "__root";

export const EMPTY = "∅";

/** `{a, b, c, +4}`: at most `max` items, then how many more. */
export function fmtSet(items: string[], max = 3): string {
  if (items.length === 0) return EMPTY;
  const shown = items.slice(0, max);
  const more = items.length - shown.length;
  return `{${shown.join(", ")}${more > 0 ? `, +${more}` : ""}}`;
}

export function noteText(n: Note): string {
  const base = `${n.verb} ${fmtSet(n.data)}`;
  return n.from.length > 0 ? `${base} from ${fmtSet(n.from)}` : base;
}

const MONO = 7.3; // px per character, 12px monospace
const TEXT = 7.6; // px per character, 14px UI font
const PAD = 14;
const HEADER = 40; // an open box's title bar
const MAX_W = 340;

function width(chars: number, per: number): number {
  return Math.min(MAX_W, Math.ceil(chars * per) + PAD * 2);
}

/** At most this many annotations draw in a box; the inspector lists them all. */
export const MAX_NOTES = 4;
const ORDER = { delivers: 0, updates: 1, creates: 2, reads: 3 };

/** The annotations a box draws: deliveries first, then updates, creations, reads. */
export function shownNotes(notes: Note[]): { shown: Note[]; more: number } {
  const sorted = notes.slice().sort((a, b) => ORDER[a.verb] - ORDER[b.verb]);
  return { shown: sorted.slice(0, MAX_NOTES), more: Math.max(0, notes.length - MAX_NOTES) };
}

/** How big a closed box or function draws: its title, then one line per annotation shown. */
export function leafSize(b: VisibleBox, notes: Note[], gaps: number): { w: number; h: number } {
  const { shown, more } = shownNotes(notes);
  const lines = shown.map(noteText);
  if (more > 0) lines.push(`+${more} more`);
  const sub = b.kind === "function" || b.kind === "store" || b.kind === "actor" ? 0 : 1;
  const w = Math.max(
    width(b.label.length, TEXT) + (b.children > 0 ? 64 : 0),
    b.kind === "usecase" ? width("use case · open to see its diagram".length, TEXT) : 0,
    ...lines.map((l) => width(l.length, MONO)),
    b.kind === "actor" ? 110 : 150,
  );
  const h = 22 + PAD * 2 + sub * 18 + lines.length * 18 + Math.min(gaps, 2) * 18;
  return { w, h };
}

export function edgeLabel(given: string[], got: string[]): [string, string] {
  return [`Exchange ${fmtSet(given)}`, `For ${fmtSet(got)}`];
}

/** `when …`, cut to fit a label. */
export function whenLabel(when: string | null): string | null {
  if (!when) return null;
  return when.length > 40 ? `when ${when.slice(0, 39)}…` : `when ${when}`;
}

const LABEL_MAX = 300;
const LABEL_H = 34;

export function labelWidth(l1: string, l2: string): number {
  return Math.min(LABEL_MAX, Math.ceil(Math.max(l1.length, l2.length) * 6.7) + 16);
}

/** Absolute positions of every visible box. */
export function absolute(view: View, placed: Map<string, Placed>): Map<string, Placed> {
  const parentOf = new Map(view.boxes.map((b) => [b.id, b.parent]));
  const out = new Map<string, Placed>();
  for (const [id, p] of placed) {
    let x = 0;
    let y = 0;
    for (let cur: string | null | undefined = id; cur; cur = parentOf.get(cur)) {
      const q = placed.get(cur);
      x += q?.x ?? 0;
      y += q?.y ?? 0;
    }
    out.set(id, { ...p, x, y });
  }
  return out;
}

/**
 * Where each exchange's label sits: at the middle of its line, moved down just enough
 * not to cover a label already placed. Returns centres, in absolute coordinates.
 */
export function placeLabels(view: View, placed: Map<string, Placed>): Map<number, { x: number; y: number }> {
  const abs = absolute(view, placed);
  const want = view.exchanges
    .map((x) => {
      const s = abs.get(x.asker);
      const t = abs.get(x.answerer);
      if (!s || !t) return null;
      const [l1, l2] = edgeLabel(x.given, x.got);
      const l3 = whenLabel(x.when) ?? "";
      return {
        id: x.id,
        x: (s.x + s.w + t.x) / 2,
        y: (s.y + s.h / 2 + t.y + t.h / 2) / 2,
        w: Math.max(labelWidth(l1, l2), labelWidth(l3, "")),
        h: l3 ? LABEL_H + 14 : LABEL_H,
      };
    })
    .filter((w) => w !== null)
    .sort((a, b) => a.y - b.y || a.x - b.x || a.id - b.id);
  const done: { x: number; y: number; w: number; h: number }[] = [];
  const out = new Map<number, { x: number; y: number }>();
  for (const l of want) {
    let y = l.y;
    for (let moved = true; moved;) {
      moved = false;
      for (const d of done) {
        if (Math.abs(d.x - l.x) < (d.w + l.w) / 2 + 4 && Math.abs(d.y - y) < (d.h + l.h) / 2 + 4) {
          // Only when that lowers it: after a move, rounding can leave the label still
          // touching the one it cleared, and moving it to the same place again never ends.
          const below = d.y + (d.h + l.h) / 2 + 4;
          if (below > y) {
            y = below;
            moved = true;
          }
        }
      }
    }
    done.push({ x: l.x, y, w: l.w, h: l.h });
    out.set(l.id, { x: l.x, y });
  }
  return out;
}

export interface Placed {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Positions for every visible box, each relative to the open box that holds it. */
export async function layout(view: View): Promise<Map<string, Placed>> {
  const byParent = new Map<string | null, VisibleBox[]>();
  for (const b of view.boxes) {
    const list = byParent.get(b.parent) ?? [];
    list.push(b);
    byParent.set(b.parent, list);
  }
  const notesOf = new Map<string, Note[]>();
  for (const n of view.notes) notesOf.set(n.box, [...(notesOf.get(n.box) ?? []), n]);
  const gapsOf = new Map<string, number>();
  for (const g of view.gaps) gapsOf.set(g.box, (gapsOf.get(g.box) ?? 0) + 1);

  // Each open box is laid out on its own, so long chains can wrap inside it. An exchange
  // between boxes in different open boxes is laid out as an edge between the two boxes
  // that hold them side by side; React Flow still draws it end to end.
  const parentOf = new Map(view.boxes.map((b) => [b.id, b.parent]));
  const ancestry = (id: string): string[] => {
    const out: string[] = [];
    for (let cur: string | null | undefined = id; cur; cur = parentOf.get(cur)) out.unshift(cur);
    return out;
  };
  const edgesIn = new Map<string, ElkExtendedEdge[]>();
  const seen = new Set<string>();
  // Labels are not given to ELK (they stop it wrapping); the gap between layers leaves
  // room for the widest one instead, and placeLabels keeps them apart.
  const labelRoom = new Map<string, number>();
  for (const x of view.exchanges) {
    const a = ancestry(x.asker);
    const b = ancestry(x.answerer);
    let i = 0;
    while (i < a.length && i < b.length && a[i] === b[i]) i++;
    if (i >= a.length || i >= b.length) continue;
    const container = i === 0 ? ROOT : a[i - 1];
    const key = `${container} ${a[i]} ${b[i]}`;
    const [l1, l2] = edgeLabel(x.given, x.got);
    const w = labelWidth(l1, l2);
    labelRoom.set(container, Math.max(labelRoom.get(container) ?? 0, w));
    if (seen.has(key)) continue;
    seen.add(key);
    const list = edgesIn.get(container) ?? [];
    list.push({ id: `x${x.id}`, sources: [a[i]], targets: [b[i]] });
    edgesIn.set(container, list);
  }
  const wrapping = {
    "elk.algorithm": "layered",
    "elk.direction": "RIGHT",
    "elk.spacing.nodeNode": "36",
    "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
    // Long chains wrap into rows, so a view fits a window instead of one long strip.
    "elk.layered.wrapping.strategy": "MULTI_EDGE",
    "elk.aspectRatio": "1.6",
  };

  const between = (container: string): Record<string, string> => ({
    "elk.layered.spacing.nodeNodeBetweenLayers": String(Math.min(LABEL_MAX, (labelRoom.get(container) ?? 40) + 40)),
  });

  // Sorted by id so every teammate sees the same diagram (design: Determinism).
  const build = (b: VisibleBox): ElkNode => {
    const kids = (byParent.get(b.id) ?? []).slice().sort((a, c) => a.id.localeCompare(c.id));
    if (b.open && kids.length > 0) {
      return {
        id: b.id,
        layoutOptions: {
          ...wrapping,
          ...between(b.id),
          "elk.padding": `[top=${HEADER + 12},left=20,bottom=20,right=20]`,
          "elk.nodeSize.constraints": "MINIMUM_SIZE",
          "elk.nodeSize.minimum": `(${width(b.label.length, TEXT) + 80}, 80)`,
        },
        children: kids.map(build),
        edges: edgesIn.get(b.id) ?? [],
      };
    }
    const s = leafSize(b, notesOf.get(b.id) ?? [], gapsOf.get(b.id) ?? 0);
    return { id: b.id, width: s.w, height: s.h };
  };
  const tops = (byParent.get(null) ?? []).slice().sort((a, c) => {
    // Actors first, on the left.
    const ka = a.kind === "actor" ? 0 : 1;
    const kc = c.kind === "actor" ? 0 : 1;
    return ka - kc || a.id.localeCompare(c.id);
  });
  const graph: ElkNode = {
    id: ROOT,
    layoutOptions: { ...wrapping, ...between(ROOT), "elk.hierarchyHandling": "SEPARATE_CHILDREN" },
    children: tops.map(build),
    edges: edgesIn.get(ROOT) ?? [],
  };
  elk ??= new ELK({ workerUrl });
  const out = await elk.layout(graph);
  const placed = new Map<string, Placed>();
  const walk = (n: ElkNode): void => {
    for (const c of n.children ?? []) {
      placed.set(c.id, { id: c.id, x: c.x ?? 0, y: c.y ?? 0, w: c.width ?? 0, h: c.height ?? 0 });
      walk(c);
    }
  };
  walk(out);
  return placed;
}

/** What changed between two views of the same open boxes, for the pulse after a save. */
export interface Changes {
  boxes: Set<string>;
  exchanges: Set<number>;
}

/** An exchange by what it says, not its index, which shifts between runs. */
function exchangeKey(x: Exchange): string {
  return `${x.asker}|${x.answerer}|${x.given.join(",")}|${x.got.join(",")}|${x.when ?? ""}`;
}

/**
 * Boxes that are new or whose annotations or gaps changed, and exchanges that are new or
 * carry other data (design: Live updates, the changed nodes and edges pulse).
 */
export function changes(before: View, after: View): Changes {
  const sig = (v: View, id: string): string =>
    JSON.stringify([v.notes.filter((n) => n.box === id), v.gaps.filter((g) => g.box === id).map((g) => g.text)]);
  const had = new Set(before.boxes.map((b) => b.id));
  const boxes = new Set(after.boxes.filter((b) => !had.has(b.id) || sig(before, b.id) !== sig(after, b.id)).map((b) => b.id));
  const old = new Set(before.exchanges.map(exchangeKey));
  const exchanges = new Set(after.exchanges.filter((x) => !old.has(exchangeKey(x))).map((x) => x.id));
  return { boxes, exchanges };
}
