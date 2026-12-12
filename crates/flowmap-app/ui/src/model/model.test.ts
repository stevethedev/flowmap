import { describe, expect, it } from "vitest";
import type { BoxKind, ExchangeChange } from "../types";
import { boxFacts, countsFunctions, crumbs, groupBy, kindOfId } from "./boxes";
import { MAX_FOCUS, MIN_READABLE, focusRect, shotOf } from "./camera";
import { CARD, cardSize, linkKey, linksOf, roundedPath, rowLines } from "./links";
import { outlineKey, outlineRows } from "./outline";
import { asCamera, asSelection, parseJson } from "./saved";
import { searchBoxes } from "./search";
import { exchangePickedBy, markOf, strongest } from "./selection";
import { SINCE_BADGE, plural, sinceOf, sinceSentence, xkey } from "./since";
import { box, commit, comparison, exchange, note, view } from "./test-data";

const change = (over: Partial<ExchangeChange>): ExchangeChange => ({
  change: "added",
  id: null,
  asker: "a",
  answerer: "b",
  given: [],
  got: [],
  was_given: [],
  was_got: [],
  ...over,
});

describe("groupBy", () => {
  it("keeps each group in the items' order", () => {
    const groups = groupBy(["b1", "a1", "b2", "a2"], (s) => s[0]);
    expect([...groups]).toEqual([
      ["b", ["b1", "b2"]],
      ["a", ["a1", "a2"]],
    ]);
  });

  it("can group by null", () => {
    expect(
      groupBy([box("x"), box("y", { parent: "x" })], (b) => b.parent)
        .get(null)
        ?.map((b) => b.id),
    ).toEqual(["x"]);
  });
});

describe("box facts", () => {
  it("counts functions only in containers", () => {
    const kinds: BoxKind[] = ["system", "folder", "file", "usecase", "function", "store", "actor"];
    expect(kinds.filter(countsFunctions)).toEqual(["system", "folder", "file"]);
  });

  it("groups annotations and gap texts by box", () => {
    const facts = boxFacts(
      view({
        notes: [note("f", "reads", ["a"]), note("g", "creates", ["b"]), note("f", "delivers", ["c"])],
        gaps: [
          { box: "f", text: "unbalanced" },
          { box: "f", text: "unknown callee" },
        ],
      }),
    );
    expect(facts.notesOf.get("f")?.map((n) => n.verb)).toEqual(["reads", "delivers"]);
    expect(facts.gapsOf.get("f")).toEqual(["unbalanced", "unknown callee"]);
    expect(facts.gapsOf.get("g")).toBeUndefined();
  });

  it("lists the data on the lines each box asks or answers", () => {
    const facts = boxFacts(
      view({
        exchanges: [exchange(0, "a", "b", { given: ["x"], got: ["y"] }), exchange(1, "b", "c", { given: ["x", "z"] })],
      }),
    );
    expect(facts.linesOf.get("a")).toEqual(["x", "y"]);
    expect(facts.linesOf.get("b")).toEqual(["x", "y", "x", "z"]);
    expect(facts.linesOf.get("c")).toEqual(["x", "z"]);
  });

  it("has nothing for no view", () => {
    expect(boxFacts(null).notesOf.size + boxFacts(null).gapsOf.size + boxFacts(null).linesOf.size).toBe(0);
  });

  it("lists a box's containers outermost first", () => {
    const boxes = [
      box("src/", { kind: "folder" }),
      box("src/a.ts", { kind: "file", parent: "src/" }),
      box("src/a.ts#f", { parent: "src/a.ts" }),
    ];
    const boxOf = new Map(boxes.map((b) => [b.id, b]));
    expect(crumbs("src/a.ts#f", boxOf).map((b) => b.id)).toEqual(["src/", "src/a.ts", "src/a.ts#f"]);
    expect(crumbs("gone", boxOf)).toEqual([]);
  });

  it("tells a box's kind from its id", () => {
    const known = new Map<string, BoxKind>([["pkg", "system"]]);
    expect(["actor:User", "store:db", "case:x", "a.ts#f", "src/", "pkg", "a.ts"].map((id) => kindOfId(id, known))).toEqual([
      "actor",
      "store",
      "usecase",
      "function",
      "folder",
      "system",
      "file",
    ]);
  });
});

describe("marks", () => {
  const trace = { datum: "user", path: { upstream: ["id"], downstream: ["email"] } };

  it("marks the traced datum, its path, and fades the rest", () => {
    expect(["user", "id", "email", "other"].map((d) => markOf(trace, d))).toEqual(["datum", "path", "path", "faded"]);
    expect(markOf(null, "user")).toBe("plain");
  });

  it("gives a line its strongest mark", () => {
    expect(strongest(["faded", "path"], true)).toBe("path");
    expect(strongest(["path", "datum"], true)).toBe("datum");
    expect(strongest(["faded"], true)).toBe("faded");
    expect(strongest([], false)).toBe("plain");
  });
});

describe("saved view", () => {
  it("reads JSON, or null", () => {
    expect(parseJson('{"a":1}')).toEqual({ a: 1 });
    expect(parseJson("{")).toBeNull();
    expect(parseJson(null)).toBeNull();
    expect(parseJson("")).toBeNull();
  });

  it("takes only a whole camera", () => {
    expect(asCamera({ x: 1, y: 2, zoom: 0.5, extra: true })).toEqual({ x: 1, y: 2, zoom: 0.5 });
    expect(asCamera({ x: 1, y: 2 })).toBeNull();
    expect(asCamera("camera")).toBeNull();
  });

  it("takes only a selection of the right shape", () => {
    expect(asSelection({ kind: "box", id: "a" })).toEqual({ kind: "box", id: "a" });
    expect(asSelection({ kind: "exchange", id: 3 })).toEqual({ kind: "exchange", id: 3 });
    expect(asSelection({ kind: "exchange", id: "3" })).toBeNull();
    expect(asSelection({ kind: "other", id: "a" })).toBeNull();
    expect(asSelection(null)).toBeNull();
  });
});

describe("since an earlier commit", () => {
  it("keys an exchange by what it says", () => {
    expect(xkey("a", "b", ["x", "y"], ["z"])).toBe("a>b:x,y=>z");
  });

  it("marks boxes new, changed, or changed inside, changed winning over inside", () => {
    const s = sinceOf(
      commit("abcdef0123"),
      comparison({
        boxes: [
          { id: "n", label: "n", kind: "function", change: "added", parent: null },
          { id: "r", label: "r", kind: "function", change: "removed", parent: null },
        ],
        changed: ["c"],
        inside: ["c", "i"],
      }),
    );
    expect([...s.boxes]).toEqual([
      ["n", "added"],
      ["c", "changed"],
      ["i", "inside"],
    ]);
  });

  it("keeps what a changed exchange gave and got then, and skips removed ones", () => {
    const s = sinceOf(
      commit("abcdef0123"),
      comparison({
        exchanges: [
          change({ change: "added", given: ["x"] }),
          change({ change: "changed", given: ["y"], was_given: ["old"], was_got: ["back"] }),
          change({ change: "removed", given: ["z"] }),
        ],
      }),
    );
    expect(s.exchanges.get(xkey("a", "b", ["x"], []))).toEqual({ change: "added", was: null });
    expect(s.exchanges.get(xkey("a", "b", ["y"], []))).toEqual({ change: "changed", was: { given: ["old"], got: ["back"] } });
    expect(s.exchanges.size).toBe(2);
  });

  it("says what differs in one sentence", () => {
    const cmp = comparison({
      boxes: [
        { id: "n", label: "n", kind: "function", change: "added", parent: null },
        { id: "r", label: "r", kind: "function", change: "removed", parent: null },
      ],
      exchanges: [change({ change: "added" }), change({ change: "added" }), change({ change: "removed" })],
      changed: [],
      inside: ["i"],
    });
    expect(sinceSentence(cmp)).toBe("1 new and 0 changed box, 2 new and 0 changed lines, 2 gone, 1 closed box changed inside.");
    expect(sinceSentence(comparison({ changed: ["a", "b"] }))).toBe("0 new and 2 changed boxes, 0 new and 0 changed lines, 0 gone.");
  });

  it("names its badges", () => {
    expect(SINCE_BADGE).toEqual({ added: "new", changed: "changed", inside: "changed inside" });
    expect([plural(1, "box", "boxes"), plural(0, "box", "boxes")]).toEqual(["1 box", "0 boxes"]);
  });
});

describe("outline", () => {
  const boxes = [
    box("b.ts", { kind: "file", label: "b.ts", open: true, children: 1 }),
    box("b.ts#f", { label: "f", parent: "b.ts" }),
    box("a.ts", { kind: "file", label: "a.ts", children: 2 }),
    box("actor:User", { kind: "actor", label: "User" }),
  ];
  const rows = outlineRows(view({ boxes, exchanges: [exchange(7, "actor:User", "b.ts#f")] }));

  it("puts actors first, then boxes by label, each followed by what it asks", () => {
    expect(rows.map((r) => `${r.level} ${r.key}`)).toEqual(["1 b:actor:User", "2 x:7", "1 b:a.ts", "1 b:b.ts", "2 b:b.ts#f"]);
  });

  it("moves with the arrows and the ends, staying inside", () => {
    expect(outlineKey(rows, 0, "ArrowDown")).toEqual({ to: 1 });
    expect(outlineKey(rows, 0, "ArrowUp")).toEqual({ to: 0 });
    expect(outlineKey(rows, 4, "ArrowDown")).toEqual({ to: 4 });
    expect(outlineKey(rows, 2, "End")).toEqual({ to: 4 });
    expect(outlineKey(rows, 2, "Home")).toEqual({ to: 0 });
  });

  it("opens and closes with Right and Left, and steps in and out", () => {
    expect(outlineKey(rows, 2, "ArrowRight")).toEqual({ toggle: "a.ts", opening: true });
    expect(outlineKey(rows, 3, "ArrowRight")).toEqual({ to: 4 });
    expect(outlineKey(rows, 3, "ArrowLeft")).toEqual({ toggle: "b.ts", opening: false });
    expect(outlineKey(rows, 4, "ArrowLeft")).toEqual({ to: 3 });
    expect(outlineKey(rows, 1, "ArrowLeft")).toEqual({ to: 0 });
  });

  it("handles a key that does nothing here, so the page does not scroll", () => {
    expect(outlineKey(rows, 0, "ArrowRight")).toEqual({ to: 0 });
    expect(outlineKey(rows, 0, "ArrowLeft")).toEqual({ to: 0 });
  });

  it("selects with Enter and Space, and leaves other keys alone", () => {
    expect(outlineKey(rows, 1, "Enter")).toEqual({ select: rows[1] });
    expect(outlineKey(rows, 1, " ")).toEqual({ select: rows[1] });
    expect(outlineKey(rows, 1, "a")).toBeNull();
    expect(outlineKey([], 0, "ArrowDown")).toBeNull();
  });
});

describe("search of the boxes on screen", () => {
  const boxes = [
    box("case:pay", { label: "Pay invoice" }),
    box("case:inv", { label: "Invoice email", parent: "sys" }),
    box("x", { label: "Other" }),
  ];

  it("finds labels that hold the query, case-blind, starts-with first", () => {
    expect(searchBoxes(boxes, "  INVOICE ")).toEqual([
      { kind: "box", box: "case:inv", label: "Invoice email", detail: "sys", datum: null },
      { kind: "box", box: "case:pay", label: "Pay invoice", detail: "", datum: null },
    ]);
  });

  it("returns at most 30", () => {
    expect(
      searchBoxes(
        Array.from({ length: 40 }, (_, i) => box(`b${i}`)),
        "b",
      ),
    ).toHaveLength(30);
  });
});

describe("camera", () => {
  const boxes = [box("a", { open: true, children: 1 }), box("a#f", { parent: "a" }), box("b")];
  const placed = new Map([
    ["a", { id: "a", x: 100, y: 50, w: 400, h: 300 }],
    ["a#f", { id: "a#f", x: 20, y: 60, w: 150, h: 80 }],
    ["b", { id: "b", x: 600, y: 0, w: 200, h: 100 }],
  ]);

  it("frames a focused box where it is on the page, or all top-level boxes", () => {
    expect(focusRect(view({ boxes }), placed, "a#f")).toEqual({ x: 120, y: 110, width: 150, height: 80 });
    expect(focusRect(view({ boxes }), placed, null)).toEqual({ x: 100, y: 0, width: 700, height: 350 });
    expect(focusRect(view({ boxes }), placed, "gone")).toEqual({ x: 100, y: 0, width: 700, height: 350 });
  });

  const stage = { width: 1000, height: 800 };

  it("centres one small focused box at a comfortable size", () => {
    const shot = shotOf({ x: 100, y: 100, width: 100, height: 50 }, stage, true);
    expect(shot).toEqual({ camera: { x: -(150 - 500 / MAX_FOCUS) * MAX_FOCUS, y: -(125 - 400 / MAX_FOCUS) * MAX_FOCUS, zoom: MAX_FOCUS } });
  });

  it("fits what fits", () => {
    const rect = { x: 0, y: 0, width: 900, height: 600 };
    expect(shotOf(rect, stage, false)).toEqual({ fit: rect });
    expect(shotOf({ x: 0, y: 0, width: 100, height: 50 }, stage, false)).toEqual({ fit: { x: 0, y: 0, width: 100, height: 50 } });
    expect(shotOf(rect, null, true)).toEqual({ fit: rect });
  });

  it("shows the left of something too big at half size", () => {
    const shot = shotOf({ x: 40, y: 0, width: 5000, height: 400 }, stage, false);
    expect(shot).toEqual({ camera: { x: -(40 - 16) * MIN_READABLE, y: -(200 - 400 / MIN_READABLE) * MIN_READABLE, zoom: MIN_READABLE } });
  });
});

describe("links", () => {
  it("draws every exchange one box asks another as one line, in the view's order", () => {
    const v = view({
      exchanges: [exchange(0, "a", "b"), exchange(1, "b", "a"), exchange(2, "a", "b", { given: ["x"] }), exchange(3, "a", "c")],
    });
    const links = linksOf(v);
    expect(links.map((l) => [l.asker, l.answerer, l.exchanges.map((x) => x.id)])).toEqual([
      ["a", "b", [0, 2]],
      ["a", "c", [3]],
      ["b", "a", [1]],
    ]);
  });

  it("keeps two boxes apart however their ids read together", () => {
    expect(linkKey("a b", "c")).not.toBe(linkKey("a", "b c"));
  });

  it("writes a row as what is given, what comes back, and when", () => {
    expect(rowLines(exchange(0, "a", "b", { given: ["id"] }))).toEqual(["Exchange {id}", "For ∅"]);
    expect(rowLines(exchange(0, "a", "b", { when: "ready" }))).toEqual(["Exchange ∅", "For ∅", "when ready"]);
  });

  it("sizes a card by its longest line and one row per exchange", () => {
    const [one] = linksOf(view({ exchanges: [exchange(0, "a", "b", { given: ["abc"] })] }));
    const [two] = linksOf(view({ exchanges: [exchange(0, "a", "b", { given: ["abc"] }), exchange(1, "a", "b", { when: "ready" })] }));
    const row = 2 * CARD.line + CARD.padY;
    const frame = CARD.mark + 2 * CARD.padX + 2 * CARD.border;
    expect(cardSize(one)).toEqual({ w: Math.ceil("Exchange {abc}".length * CARD.char + CARD.chip) + frame, h: row + 2 });
    // The second row has a third line, and a 1px rule above it.
    expect(cardSize(two).h).toBe(row + (3 * CARD.line + CARD.padY) + 1 + 2);
  });

  it("leaves room for a chip per datum shown, and none for nothing", () => {
    const width = (given: string[]): number => {
      const [l] = linksOf(view({ exchanges: [exchange(0, "a", "b", { given })] }));
      return cardSize(l).w;
    };
    const frame = CARD.mark + 2 * CARD.padX + 2 * CARD.border;
    expect(width(["a", "b"])).toBe(Math.ceil("Exchange {a, b}".length * CARD.char + 2 * CARD.chip) + frame);
    // Three chips, then "+2" as text.
    expect(width(["a", "b", "c", "d", "e"])).toBe(Math.ceil("Exchange {a, b, c, +2}".length * CARD.char + 3 * CARD.chip) + frame);
    expect(width([])).toBe(Math.ceil("Exchange ∅".length * CARD.char) + frame);
  });

  it("is never wider than a card draws", () => {
    const [l] = linksOf(view({ exchanges: [exchange(0, "a", "b", { given: ["x".repeat(500)] })] }));
    expect(cardSize(l).w).toBe(CARD.maxW);
  });
});

describe("roundedPath", () => {
  it("draws nothing without points, and a straight line between two", () => {
    expect(roundedPath([])).toBe("");
    expect(
      roundedPath([
        { x: 0, y: 0 },
        { x: 10, y: 0 },
      ]),
    ).toBe("M0,0 L10,0");
  });

  it("rounds a corner, by no more than half of the shorter side", () => {
    expect(
      roundedPath(
        [
          { x: 0, y: 0 },
          { x: 100, y: 0 },
          { x: 100, y: 100 },
        ],
        8,
      ),
    ).toBe("M0,0 L92,0 Q100,0 100,8 L100,100");
    expect(
      roundedPath(
        [
          { x: 0, y: 0 },
          { x: 100, y: 0 },
          { x: 100, y: 6 },
        ],
        8,
      ),
    ).toBe("M0,0 L97,0 Q100,0 100,3 L100,6");
  });
});

describe("a line React Flow selects", () => {
  // Line a→b carries exchanges 4 and 5.
  const firstOf = (line: string): number | undefined => (line === "a→b" ? 4 : undefined);

  it("selects the line's first exchange, as a click on the line does", () => {
    expect(exchangePickedBy([{ type: "select", id: "a→b", selected: true }], firstOf)).toBe(4);
  });

  it("selects nothing when React Flow only clears its selection, or changes something else", () => {
    expect(exchangePickedBy([{ type: "select", id: "a→b", selected: false }], firstOf)).toBeNull();
    expect(exchangePickedBy([{ type: "remove", id: "a→b" }], firstOf)).toBeNull();
    expect(exchangePickedBy([{ type: "select", id: "gone", selected: true }], firstOf)).toBeNull();
  });
});
