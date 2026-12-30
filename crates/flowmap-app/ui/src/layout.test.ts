import ELK from "elkjs/lib/elk.bundled.js";
import { describe, expect, it } from "vitest";
import {
  MAX_NOTES,
  absolute,
  changes,
  elkGraph,
  layout,
  leafSize,
  noteText,
  readLayout,
  shownNotes,
  type Engine,
  type Layout,
  type Placed,
} from "./layout";
import { linkKey } from "./model/links";
import { EMPTY, edgeLabel, fmtSet, whenLabel } from "./model/text";
import type { Exchange, Note, View, VisibleBox } from "./types";

const box = (id: string, over: Partial<VisibleBox> = {}): VisibleBox => ({
  id,
  kind: "function",
  label: id,
  parent: null,
  open: false,
  children: 0,
  note: null,
  functions: 0,
  ...over,
});

const exchange = (id: number, asker: string, answerer: string, over: Partial<Exchange> = {}): Exchange => ({
  id,
  asker,
  answerer,
  given: [],
  got: [],
  when: null,
  ...over,
});

const note = (box: string, verb: Note["verb"], data: string[], from: string[] = []): Note => ({ box, verb, data, from });

const view = (over: Partial<View> = {}): View => ({
  actors: [],
  boxes: [],
  exchanges: [],
  notes: [],
  gaps: [],
  parts: [],
  names: [],
  members: [],
  ...over,
});

const at = (id: string, x: number, y: number, w = 100, h = 50): Placed => ({ id, x, y, w, h });

describe("fmtSet", () => {
  it("writes nothing as the empty set", () => {
    expect(fmtSet([])).toBe(EMPTY);
  });

  it("lists up to max items, then how many more", () => {
    expect(fmtSet(["a", "b"])).toBe("{a, b}");
    expect(fmtSet(["a", "b", "c"])).toBe("{a, b, c}");
    expect(fmtSet(["a", "b", "c", "d", "e"])).toBe("{a, b, c, +2}");
    expect(fmtSet(["a", "b", "c"], 1)).toBe("{a, +2}");
  });
});

describe("noteText", () => {
  it("names what a box does with which data", () => {
    expect(noteText(note("f", "reads", ["user"]))).toBe("reads {user}");
  });

  it("adds what the data is made from", () => {
    expect(noteText(note("f", "creates", ["total"], ["items", "tax"]))).toBe("creates {total} from {items, tax}");
  });
});

describe("shownNotes", () => {
  it("puts deliveries first, then updates, creations and reads", () => {
    const notes = [note("f", "reads", ["a"]), note("f", "creates", ["b"]), note("f", "delivers", ["c"]), note("f", "updates", ["d"])];
    expect(shownNotes(notes).shown.map((n) => n.verb)).toEqual(["delivers", "updates", "creates", "reads"]);
  });

  it(`draws at most ${MAX_NOTES} and counts the rest`, () => {
    const notes = Array.from({ length: MAX_NOTES + 2 }, (_, i) => note("f", "reads", [`d${i}`]));
    const { shown, more } = shownNotes(notes);
    expect(shown).toHaveLength(MAX_NOTES);
    expect(more).toBe(2);
  });

  it("leaves the caller's list in its order", () => {
    const notes = [note("f", "reads", ["a"]), note("f", "delivers", ["b"])];
    shownNotes(notes);
    expect(notes.map((n) => n.verb)).toEqual(["reads", "delivers"]);
  });
});

describe("leafSize", () => {
  it("gives each kind its smallest width", () => {
    // An actor's offset second edge takes 4px on two sides.
    expect(leafSize(box("a", { kind: "actor" }), [], 0)).toEqual({ w: 114, h: 54 });
    expect(leafSize(box("f"), [], 0)).toEqual({ w: 150, h: 50 });
    // A file has a second line under its title.
    expect(leafSize(box("f", { kind: "file" }), [], 0)).toEqual({ w: 150, h: 68 });
  });

  it("grows a line per annotation and a line per gap, at most two gaps", () => {
    const one = leafSize(box("f"), [note("f", "reads", ["x"])], 0);
    expect(one.h).toBe(68);
    expect(leafSize(box("f"), [], 1).h).toBe(68);
    expect(leafSize(box("f"), [], 5).h).toBe(leafSize(box("f"), [], 2).h);
  });

  it("is never wider than the widest a box draws", () => {
    expect(leafSize(box("x".repeat(500)), [], 0).w).toBe(340);
  });

  it("leaves room for each kind's shape beside its text", () => {
    const label = "a_box_with_a_long_enough_name";
    const w = (kind: VisibleBox["kind"]): number => leafSize(box(label, { kind }), [], 0).w;
    const fn = w("function");
    expect(w("store") - fn).toBe(26); // the compartment
    expect(w("file") - fn).toBe(22); // the glyph beside the title
    expect(w("folder") - fn).toBe(22);
    expect(w("system") - fn).toBe(0);
    expect(leafSize(box(label, { kind: "folder" }), [], 0).h - leafSize(box(label, { kind: "file" }), [], 0).h).toBe(6); // the tab
  });

  it("leaves room for the Open button on a box with children", () => {
    const label = "a_function_with_a_long_name";
    expect(leafSize(box(label, { children: 2 }), [], 0).w - leafSize(box(label), [], 0).w).toBe(64);
  });
});

describe("labels", () => {
  it("says what is given and what comes back", () => {
    expect(edgeLabel(["id"], [])).toEqual(["Exchange {id}", `For ${EMPTY}`]);
  });

  it("cuts a long condition", () => {
    expect(whenLabel(null)).toBeNull();
    expect(whenLabel("ready")).toBe("when ready");
    const long = "x".repeat(41);
    expect(whenLabel(long)).toBe(`when ${"x".repeat(39)}…`);
    expect(whenLabel("x".repeat(40))).toBe(`when ${"x".repeat(40)}`);
  });
});

describe("absolute", () => {
  it("adds the positions of every box a box is drawn inside", () => {
    const v = view({ boxes: [box("outer", { open: true }), box("mid", { parent: "outer", open: true }), box("leaf", { parent: "mid" })] });
    const placed = new Map([
      ["outer", at("outer", 10, 20)],
      ["mid", at("mid", 5, 5)],
      ["leaf", at("leaf", 1, 2, 30, 40)],
    ]);
    const abs = absolute(v, placed);
    expect(abs.get("outer")).toEqual(at("outer", 10, 20));
    expect(abs.get("mid")).toEqual(at("mid", 15, 25));
    expect(abs.get("leaf")).toEqual(at("leaf", 16, 27, 30, 40));
  });
});

// Where a line or card covers what it should not, after a real ELK layout.
type Rect = { x: number; y: number; w: number; h: number };
const overlaps = (p: Rect, q: Rect): boolean => p.x < q.x + q.w && q.x < p.x + p.w && p.y < q.y + q.h && q.y < p.y + p.h;
const inside = (x: number, y: number, r: Rect): boolean => x > r.x + 1 && x < r.x + r.w - 1 && y > r.y + 1 && y < r.y + r.h - 1;

function collisions(v: View, l: Layout): string[] {
  const abs = absolute(v, l.boxes);
  const leaves = v.boxes
    .filter((b) => !b.open)
    .flatMap((b) => {
      const r = abs.get(b.id);
      return r ? [r] : [];
    });
  const out: string[] = [];
  const cards: { key: string; card: Rect }[] = [];
  for (const [key, route] of l.routes) {
    const [asker, answerer] = JSON.parse(key) as [string, string];
    route.points.slice(1).forEach((q, i) => {
      const p = route.points[i];
      for (let f = 0.05; f < 1; f += 0.05) {
        const x = p.x + (q.x - p.x) * f;
        const y = p.y + (q.y - p.y) * f;
        for (const b of leaves) if (b.id !== asker && b.id !== answerer && inside(x, y, b)) out.push(`${key} crosses ${b.id}`);
      }
    });
    if (route.card) {
      for (const b of leaves) if (overlaps(route.card, b)) out.push(`${key}'s card covers ${b.id}`);
      for (const c of cards) if (overlaps(route.card, c.card)) out.push(`${key}'s card covers ${c.key}'s`);
      cards.push({ key, card: route.card });
    }
  }
  return [...new Set(out)];
}

const bundled = (): Engine => new ELK();

// A function in an open file asks a box outside it and the boxes beside it, as the
// webview's Workspace asks its stores and backend.ts.
const nested = view({
  boxes: [
    box("src", { kind: "system", open: true, children: 2 }),
    box("app", { kind: "file", parent: "src", open: true, children: 4 }),
    box("main", { parent: "app" }),
    box("s1", { kind: "store", parent: "app" }),
    box("s2", { kind: "store", parent: "app" }),
    box("s3", { kind: "store", parent: "app" }),
    box("backend", { kind: "file", parent: "src", children: 3 }),
    box("actor:User", { kind: "actor" }),
  ],
  exchanges: [
    exchange(0, "actor:User", "main", { given: ["Click"] }),
    exchange(1, "main", "s1", { given: ["busy"] }),
    exchange(2, "main", "s1", { given: ["idle"], when: "first" }),
    exchange(3, "main", "s2", { given: ["view"] }),
    exchange(4, "main", "s3", { given: ["sel"] }),
    exchange(5, "main", "backend", { given: ["id"], got: ["project"] }),
    exchange(6, "main", "backend", { got: ["cases"] }),
  ],
});

describe("elkGraph", () => {
  it("gives each line that leaves an open box a port on its border, east going out and west coming in", () => {
    const { graph, pieces } = elkGraph(nested, true);
    const src = graph.children?.find((c) => c.id === "src");
    const app = src?.children?.find((c) => c.id === "app");
    const toBackend = pieces.get(linkKey("main", "backend"));
    expect(toBackend?.map((p) => p.container)).toEqual(["app", "src"]);
    const side = (id: string): unknown => app?.ports?.find((p) => p.id.startsWith(id))?.layoutOptions?.["elk.port.side"];
    const l = (a: string, b: string): string => `l${[...pieces.keys()].indexOf(linkKey(a, b))}:`;
    expect(side(l("main", "backend"))).toBe("EAST");
    expect(side(l("actor:User", "main"))).toBe("WEST");
    // The User's line comes in through src's west border and app's.
    expect(pieces.get(linkKey("actor:User", "main"))?.map((p) => p.container)).toEqual(["__root", "src", "app"]);
  });

  it("draws the exchanges between one pair of boxes as one line, its card on the piece that holds both ends", () => {
    const { graph, pieces } = elkGraph(nested, true);
    expect(pieces.size).toBe(5);
    const src = graph.children?.find((c) => c.id === "src");
    const top = src?.edges?.find((e) => e.id === pieces.get(linkKey("main", "backend"))?.at(-1)?.edge);
    expect(top?.labels).toHaveLength(1);
    const inner = src?.children
      ?.find((c) => c.id === "app")
      ?.edges?.find((e) => e.id === pieces.get(linkKey("main", "backend"))?.[0]?.edge);
    expect(inner?.labels).toBeUndefined();
  });

  it("wraps long chains only when asked", () => {
    expect(elkGraph(nested, true).graph.layoutOptions?.["elk.layered.wrapping.strategy"]).toBe("MULTI_EDGE");
    expect(elkGraph(nested, false).graph.layoutOptions?.["elk.layered.wrapping.strategy"]).toBeUndefined();
  });
});

describe("readLayout", () => {
  it("moves each piece out of its box and joins the pieces once at each port", () => {
    const key = linkKey("a", "b");
    const out = {
      id: "__root",
      children: [{ id: "outer", x: 100, y: 50, width: 300, height: 200, children: [{ id: "a", x: 10, y: 10, width: 50, height: 30 }] }],
      edges: [
        {
          id: "l0:__root",
          sources: [],
          targets: [],
          sections: [{ id: "s", startPoint: { x: 400, y: 80 }, endPoint: { x: 500, y: 80 } }],
          labels: [{ id: "c", x: 420, y: 60, width: 40, height: 20 }],
        },
      ],
    };
    const inner = {
      id: "l0:outer",
      sources: [],
      targets: [],
      sections: [
        {
          id: "s",
          startPoint: { x: 60, y: 25 },
          bendPoints: [
            { x: 200, y: 25 },
            { x: 200, y: 30 },
          ],
          endPoint: { x: 300, y: 30 },
        },
      ],
    };
    out.children[0]?.children?.push({ id: "b", x: 0, y: 0, width: 0, height: 0 });
    (out.children[0] as { edges?: unknown[] }).edges = [inner];
    const l = readLayout(
      out,
      new Map([
        [
          key,
          [
            { edge: "l0:outer", container: "outer" },
            { edge: "l0:__root", container: "__root" },
          ],
        ],
      ]),
    );
    expect(l.routes.get(key)?.points).toEqual([
      { x: 160, y: 75 },
      { x: 300, y: 75 },
      { x: 300, y: 80 },
      { x: 400, y: 80 },
      { x: 500, y: 80 },
    ]);
    expect(l.routes.get(key)?.card).toEqual({ id: key, x: 420, y: 60, w: 40, h: 20 });
    expect(l.boxes.get("a")).toEqual({ id: "a", x: 10, y: 10, w: 50, h: 30 });
  });

  it("leaves out a line ELK gave no route", () => {
    const l = readLayout({ id: "__root", children: [] }, new Map([[linkKey("a", "b"), [{ edge: "gone", container: "__root" }]]]));
    expect(l.routes.size).toBe(0);
  });
});

describe("layout", () => {
  it("routes every line around the boxes between its ends, and puts no card on a box or another card", async () => {
    const l = await layout(nested, bundled());
    expect(l.routes.size).toBe(5);
    expect(collisions(nested, l)).toEqual([]);
  });

  it("puts each card on its own line, so a card between two lines belongs to one", async () => {
    const l = await layout(nested, bundled());
    for (const [key, route] of l.routes) {
      const card = route.card;
      expect(card, key).not.toBeNull();
      if (!card) continue;
      const on = route.points.slice(1).some((q, i) => {
        const p = route.points[i];
        return [0.25, 0.5, 0.75].some((f) => inside(p.x + (q.x - p.x) * f, p.y + (q.y - p.y) * f, card));
      });
      expect(on, key).toBe(true);
    }
  });

  it("starts a line at its asker's border and ends it at its answerer's", async () => {
    const l = await layout(nested, bundled());
    const abs = absolute(nested, l.boxes);
    const route = l.routes.get(linkKey("main", "backend"));
    const [first, last] = [route?.points[0], route?.points.at(-1)];
    const main = abs.get("main");
    const backend = abs.get("backend");
    expect(first && main && Math.abs(first.x - (main.x + main.w))).toBeLessThan(1);
    expect(last && backend && Math.abs(last.x - backend.x)).toBeLessThan(1);
  });

  it("lays out again without wrapping when ELK cannot wrap the graph", async () => {
    const elk = bundled();
    const tried: (string | undefined)[] = [];
    const flaky: Engine = {
      layout: (g) => {
        tried.push(g.layoutOptions?.["elk.layered.wrapping.strategy"]);
        return tried.length === 1 ? Promise.reject(new Error("ELK")) : elk.layout(g);
      },
    };
    const l = await layout(nested, flaky);
    expect(tried).toEqual(["MULTI_EDGE", undefined]);
    expect(l.routes.size).toBe(5);
  });
});

describe("changes", () => {
  const before = view({
    boxes: [box("a"), box("b")],
    exchanges: [exchange(0, "a", "b", { given: ["id"] })],
    notes: [note("b", "reads", ["id"])],
  });

  it("finds nothing between a view and itself", () => {
    const c = changes(before, before);
    expect(c.boxes.size + c.exchanges.size).toBe(0);
  });

  it("marks new boxes and boxes whose annotations or gaps changed", () => {
    const after = view({
      ...before,
      boxes: [...before.boxes, box("c")],
      notes: [note("b", "reads", ["id", "name"])],
      gaps: [{ box: "a", text: "unknown callee" }],
    });
    expect([...changes(before, after).boxes].sort()).toEqual(["a", "b", "c"]);
  });

  it("matches exchanges by what they say, not by their index", () => {
    const moved = view({ ...before, exchanges: [exchange(7, "a", "b", { given: ["id"] })] });
    expect(changes(before, moved).exchanges.size).toBe(0);
    const other = view({ ...before, exchanges: [exchange(0, "a", "b", { given: ["id"], got: ["user"] })] });
    expect([...changes(before, other).exchanges]).toEqual([0]);
  });
});
