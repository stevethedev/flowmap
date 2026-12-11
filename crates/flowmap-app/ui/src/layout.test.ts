import { describe, expect, it } from "vitest";
import {
  EMPTY,
  MAX_NOTES,
  absolute,
  changes,
  edgeLabel,
  fmtSet,
  labelWidth,
  leafSize,
  noteText,
  placeLabels,
  shownNotes,
  whenLabel,
  type Placed,
} from "./layout";
import type { Exchange, Note, View, VisibleBox } from "./types";

const box = (id: string, over: Partial<VisibleBox> = {}): VisibleBox => ({
  id,
  kind: "function",
  label: id,
  parent: null,
  open: false,
  children: 0,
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
    expect(leafSize(box("a", { kind: "actor" }), [], 0)).toEqual({ w: 110, h: 50 });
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

  it("sizes a label by its longer line, up to a limit", () => {
    expect(labelWidth("abcd", "ab")).toBe(Math.ceil(4 * 6.7) + 16);
    expect(labelWidth("x".repeat(500), "")).toBe(300);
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

describe("placeLabels", () => {
  it("puts a label at the middle of its line", () => {
    const v = view({ boxes: [box("a"), box("b")], exchanges: [exchange(0, "a", "b")] });
    const placed = new Map([
      ["a", at("a", 0, 0)],
      ["b", at("b", 300, 100)],
    ]);
    expect(placeLabels(v, placed).get(0)).toEqual({ x: 200, y: 75 });
  });

  it("moves a label down until it clears the ones already placed", () => {
    const v = view({ boxes: [box("a"), box("b")], exchanges: [exchange(0, "a", "b"), exchange(1, "a", "b"), exchange(2, "a", "b")] });
    const placed = new Map([
      ["a", at("a", 0, 0)],
      ["b", at("b", 300, 0)],
    ]);
    const ys = [...placeLabels(v, placed).values()].map((p) => p.y).sort((p, q) => p - q);
    expect(ys).toHaveLength(3);
    // Each label is 34 high, with 4 between.
    expect(ys[1] - ys[0]).toBeGreaterThanOrEqual(38);
    expect(ys[2] - ys[1]).toBeGreaterThanOrEqual(38);
  });

  it("settles when rounding leaves a moved label just touching the one it cleared", () => {
    // Both labels want y = 26.35; the second moves to 26.35 + 38, and in floating point
    // |26.35 - 64.35| < 38 still holds. Moving it there again for ever hung the webview
    // (hono's fetch with hono-base.ts open); a label now moves only when that lowers it.
    const v = view({ boxes: [box("a"), box("b")], exchanges: [exchange(0, "a", "b"), exchange(1, "a", "b")] });
    const placed = new Map([
      ["a", at("a", 0, 1.35)],
      ["b", at("b", 300, 1.35)],
    ]);
    const out = placeLabels(v, placed);
    expect(out.get(0)?.y).toBeCloseTo(26.35);
    expect(out.get(1)?.y).toBeCloseTo(64.35);
  });

  it("skips a line whose ends are not drawn", () => {
    const v = view({ boxes: [box("a")], exchanges: [exchange(0, "a", "gone")] });
    expect(placeLabels(v, new Map([["a", at("a", 0, 0)]])).size).toBe(0);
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
