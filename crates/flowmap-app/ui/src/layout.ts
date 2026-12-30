// Layered layout with nested boxes (design: Web worker). ELK runs in its own worker so a
// large view never blocks the window.
import ELK, { type ElkExtendedEdge, type ElkNode, type ElkPort } from "elkjs/lib/elk-api.js";
import workerUrl from "elkjs/lib/elk-worker.min.js?url";
import { groupBy } from "./model/boxes";
import { glyphOf } from "./model/glyphs";
import { cardSize, linksOf, type Point } from "./model/links";
import { fmtSet } from "./model/text";
import type { BoxKind, Exchange, Note, View, VisibleBox } from "./types";

const ROOT = "__root";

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
export function shownNotes(notes: readonly Note[]): { shown: Note[]; more: number } {
  const sorted = notes.slice().sort((a, b) => ORDER[a.verb] - ORDER[b.verb]);
  return { shown: sorted.slice(0, MAX_NOTES), more: Math.max(0, notes.length - MAX_NOTES) };
}

/** A glyph beside a title: 14px and an 8px gap (diagram.css, `.glyph`). */
const GLYPH = 22;

/**
 * Room a closed box's shape takes beyond its text (diagram.css, "Shapes"): the store's left
 * compartment, the use case's round ends, the actor's offset second edge, the folder's tab.
 */
const SHAPE: Readonly<Record<BoxKind, { readonly w: number; readonly h: number }>> = {
  store: { w: 26, h: 0 },
  usecase: { w: 20, h: 0 },
  actor: { w: 4, h: 4 },
  folder: { w: 0, h: 6 },
  file: { w: 0, h: 0 },
  group: { w: 0, h: 0 },
  function: { w: 0, h: 0 },
  system: { w: 0, h: 0 },
};

/** How big a closed box or function draws: its title, then one line per annotation shown. */
export function leafSize(b: VisibleBox, notes: readonly Note[], gaps: number): { w: number; h: number } {
  const { shown, more } = shownNotes(notes);
  const lines = shown.map(noteText);
  if (more > 0) lines.push(`+${more} more`);
  const sub = b.kind === "function" || b.kind === "store" || b.kind === "actor" ? 0 : 1;
  // A store's glyph sits in its compartment, which SHAPE counts; the others' beside the title.
  const titleGlyph = b.kind !== "store" && glyphOf(b) !== null ? GLYPH : 0;
  const shape = SHAPE[b.kind];
  const w = Math.max(
    width(b.label.length, TEXT) + titleGlyph + (b.children > 0 ? 64 : 0),
    b.kind === "usecase" ? width("use case · open to see its diagram".length, TEXT) : 0,
    ...lines.map((l) => width(l.length, MONO)),
    b.kind === "actor" ? 110 : 150,
  );
  const h = 22 + PAD * 2 + sub * 18 + lines.length * 18 + Math.min(gaps, 2) * 18;
  return { w: w + shape.w, h: h + shape.h };
}

export interface Placed {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A line's way from asker to answerer, around the boxes between, and where its card sits. */
export interface Route {
  readonly points: readonly Point[];
  /** The card's top-left corner and size; null when no card was placed. */
  readonly card: Readonly<Placed> | null;
}

export interface Layout {
  /** Every visible box, relative to the open box that holds it. */
  readonly boxes: ReadonlyMap<string, Placed>;
  /** By link key, in absolute coordinates. */
  readonly routes: ReadonlyMap<string, Route>;
}

/** Absolute positions of every visible box. */
export function absolute(view: View, placed: ReadonlyMap<string, Placed>): Map<string, Placed> {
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

/** One part of a line, laid out inside one open box (or the diagram), in the order the line runs. */
interface Piece {
  readonly edge: string;
  readonly container: string;
}

/** The graph ELK lays out, and for each link the pieces its route is made of. */
export interface Graph {
  readonly graph: ElkNode;
  readonly pieces: ReadonlyMap<string, readonly Piece[]>;
}

const LAYERED = {
  "elk.algorithm": "layered",
  "elk.direction": "RIGHT",
  "elk.edgeRouting": "ORTHOGONAL",
  "elk.spacing.nodeNode": "36",
  "elk.layered.spacing.nodeNodeBetweenLayers": "48",
  "elk.spacing.edgeNode": "16",
  "elk.layered.spacing.edgeNodeBetweenLayers": "16",
  "elk.spacing.edgeEdge": "12",
  "elk.spacing.edgeLabel": "4",
  "elk.edgeLabels.placement": "CENTER",
  "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
  // A box sits level with the middle of what it exchanges with: lines a quarter shorter
  // than the default on the webview's own views, for a few more bends.
  "elk.layered.nodePlacement.strategy": "BRANDES_KOEPF",
  "elk.layered.nodePlacement.bk.fixedAlignment": "BALANCED",
  "elk.aspectRatio": "1.6",
};
// Long chains wrap into rows, so a view fits a window instead of one long strip.
const WRAPPING = { "elk.layered.wrapping.strategy": "MULTI_EDGE" };

/**
 * Each open box is laid out on its own, so long chains can wrap inside it. A line that
 * leaves an open box goes through a port on its border: ELK routes each piece inside its
 * own box, around the boxes there, and the pieces join at the ports. Its card is ELK's
 * label on the piece in the box that holds both ends, so ELK leaves room for it.
 */
export function elkGraph(view: View, wrap: boolean): Graph {
  const byParent = groupBy(view.boxes, (b) => b.parent);
  const notesOf = groupBy(view.notes, (n) => n.box);
  const gapsOf = groupBy(view.gaps, (g) => g.box);
  const parentOf = new Map(view.boxes.map((b) => [b.id, b.parent]));
  const ancestry = (id: string): string[] => {
    const out: string[] = [];
    for (let cur: string | null | undefined = id; cur; cur = parentOf.get(cur)) out.unshift(cur);
    return out;
  };
  const edgesIn = new Map<string, ElkExtendedEdge[]>();
  const portsOf = new Map<string, ElkPort[]>();
  const addEdge = (container: string, e: ElkExtendedEdge): void => {
    edgesIn.set(container, [...(edgesIn.get(container) ?? []), e]);
  };
  const addPort = (box: string, id: string, side: "EAST" | "WEST"): void => {
    portsOf.set(box, [...(portsOf.get(box) ?? []), { id, width: 1, height: 1, layoutOptions: { "elk.port.side": side } }]);
  };
  const pieces = new Map<string, Piece[]>();
  linksOf(view).forEach((link, n) => {
    const a = ancestry(link.asker);
    const b = ancestry(link.answerer);
    let i = 0;
    while (i < a.length && i < b.length && a[i] === b[i]) i++;
    // One end holds the other (or both are one box): there is nothing between them to route.
    if (i >= a.length || i >= b.length) return;
    const id = `l${n}`;
    const out: Piece[] = [];
    // Up from the asker to the box beside the answerer's side, through each open box's east border.
    let from = link.asker;
    for (let j = a.length - 1; j > i; j--) {
      const c = a[j - 1];
      const port = `${id}:out:${c}`;
      addPort(c, port, "EAST");
      addEdge(c, { id: `${id}:${c}`, sources: [from], targets: [port] });
      out.push({ edge: `${id}:${c}`, container: c });
      from = port;
    }
    // Down to the answerer, through each open box's west border.
    const down: Piece[] = [];
    let to = link.answerer;
    for (let j = b.length - 1; j > i; j--) {
      const c = b[j - 1];
      const port = `${id}:in:${c}`;
      addPort(c, port, "WEST");
      addEdge(c, { id: `${id}:in:${c}`, sources: [port], targets: [to] });
      down.unshift({ edge: `${id}:in:${c}`, container: c });
      to = port;
    }
    const top = i === 0 ? ROOT : a[i - 1];
    const card = cardSize(link);
    // ELK leaves room for a label only when it has text; the text itself is never drawn.
    // Inline: the line runs into the card and out, where beside it a card between two lines
    // could belong to either.
    addEdge(top, {
      id: `${id}:${top}`,
      sources: [from],
      targets: [to],
      labels: [{ id: `${id}:card`, text: link.key, width: card.w, height: card.h, layoutOptions: { "elk.edgeLabels.inline": "true" } }],
    });
    pieces.set(link.key, [...out, { edge: `${id}:${top}`, container: top }, ...down]);
  });
  const options = wrap ? { ...LAYERED, ...WRAPPING } : LAYERED;

  // Sorted by id so every teammate sees the same diagram (design: Determinism).
  const build = (b: VisibleBox): ElkNode => {
    const kids = (byParent.get(b.id) ?? []).slice().sort((a, c) => a.id.localeCompare(c.id));
    if (b.open && kids.length > 0) {
      return {
        id: b.id,
        layoutOptions: {
          ...options,
          "elk.portConstraints": "FIXED_SIDE",
          "elk.padding": `[top=${HEADER + 12},left=20,bottom=20,right=20]`,
          "elk.nodeSize.constraints": "MINIMUM_SIZE",
          "elk.nodeSize.minimum": `(${width(b.label.length, TEXT) + 80}, 80)`,
        },
        ports: portsOf.get(b.id) ?? [],
        children: kids.map(build),
        edges: edgesIn.get(b.id) ?? [],
      };
    }
    const s = leafSize(b, notesOf.get(b.id) ?? [], gapsOf.get(b.id)?.length ?? 0);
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
    layoutOptions: { ...options, "elk.hierarchyHandling": "SEPARATE_CHILDREN" },
    children: tops.map(build),
    edges: edgesIn.get(ROOT) ?? [],
  };
  return { graph, pieces };
}

/** Boxes and routes from ELK's answer: each piece's points moved out of its box, joined end to end. */
export function readLayout(out: ElkNode, pieces: ReadonlyMap<string, readonly Piece[]>): Layout {
  const boxes = new Map<string, Placed>();
  const origin = new Map<string, Point>([[ROOT, { x: 0, y: 0 }]]);
  const edges = new Map<string, ElkExtendedEdge>();
  const walk = (n: ElkNode, ox: number, oy: number): void => {
    for (const e of n.edges ?? []) edges.set(e.id, e);
    for (const c of n.children ?? []) {
      boxes.set(c.id, { id: c.id, x: c.x ?? 0, y: c.y ?? 0, w: c.width ?? 0, h: c.height ?? 0 });
      const x = ox + (c.x ?? 0);
      const y = oy + (c.y ?? 0);
      origin.set(c.id, { x, y });
      walk(c, x, y);
    }
  };
  walk(out, 0, 0);
  const routes = new Map<string, Route>();
  for (const [key, parts] of pieces) {
    const points: Point[] = [];
    let card: Placed | null = null;
    for (const { edge, container } of parts) {
      const e = edges.get(edge);
      const o = origin.get(container);
      const s = e?.sections?.[0];
      if (!e || !o || !s) continue;
      for (const p of [s.startPoint, ...(s.bendPoints ?? []), s.endPoint]) {
        const q = { x: p.x + o.x, y: p.y + o.y };
        const last = points.at(-1);
        // Where two pieces join at a port, the point is there twice.
        if (!last || Math.hypot(last.x - q.x, last.y - q.y) > 1.5) points.push(q);
      }
      const l = e.labels?.[0];
      if (l) card = { id: key, x: (l.x ?? 0) + o.x, y: (l.y ?? 0) + o.y, w: l.width ?? 0, h: l.height ?? 0 };
    }
    if (points.length >= 2) routes.set(key, { points, card });
  }
  return { boxes, routes };
}

/** What lays a graph out: ELK in a worker in the app, ELK in the test's own thread in tests. */
export interface Engine {
  layout(graph: ElkNode): Promise<ElkNode>;
}

// Made on the first layout: ELK starts its worker when constructed.
let worker: Engine | undefined;

/**
 * Positions for every box and a route for every line. ELK fails on some graphs when long
 * chains wrap and lines carry labels; those are laid out again without wrapping.
 */
export async function layout(view: View, engine?: Engine): Promise<Layout> {
  const elk = engine ?? (worker ??= new ELK({ workerUrl }));
  const wrapped = elkGraph(view, true);
  try {
    return readLayout(await elk.layout(wrapped.graph), wrapped.pieces);
  } catch {
    const flat = elkGraph(view, false);
    return readLayout(await elk.layout(flat.graph), flat.pieces);
  }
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
