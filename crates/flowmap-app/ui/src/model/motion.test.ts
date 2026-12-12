import { afterEach, describe, expect, it, vi } from "vitest";
import { linkKey } from "./links";
import { GLIDE_MS, focusOf, lineState, motionMs, reducedMotion, shouldGlide, type Shown } from "./motion";
import { box, exchange, view } from "./test-data";

// src holds a.ts (pay, refund) and b.ts (save); User asks pay; pay asks save; refund asks nothing.
const v = view({
  boxes: [
    box("actor:User", { kind: "actor" }),
    box("src", { kind: "folder", open: true }),
    box("src/a.ts", { kind: "file", parent: "src", open: true }),
    box("src/a.ts#pay", { parent: "src/a.ts" }),
    box("src/a.ts#refund", { parent: "src/a.ts" }),
    box("src/b.ts", { kind: "file", parent: "src", open: true }),
    box("src/b.ts#save", { parent: "src/b.ts" }),
  ],
  exchanges: [exchange(1, "actor:User", "src/a.ts#pay"), exchange(2, "src/a.ts#pay", "src/b.ts#save")],
});

describe("hover focus: what stays when a box is hovered", () => {
  it("keeps the box, its lines, the boxes at their other ends, and the boxes holding them", () => {
    const f = focusOf(v, "src/a.ts#pay");
    expect([...f.boxes].sort()).toEqual(["actor:User", "src", "src/a.ts", "src/a.ts#pay", "src/b.ts", "src/b.ts#save"]);
    expect([...f.links].sort()).toEqual([linkKey("actor:User", "src/a.ts#pay"), linkKey("src/a.ts#pay", "src/b.ts#save")].sort());
  });

  it("dims a sibling that the box does not exchange with", () => {
    expect(focusOf(v, "src/a.ts#pay").boxes.has("src/a.ts#refund")).toBe(false);
  });

  it("keeps an open box's insides and the lines from them", () => {
    const f = focusOf(v, "src/b.ts");
    expect(f.boxes.has("src/b.ts#save")).toBe(true);
    expect(f.boxes.has("src/a.ts#pay")).toBe(true);
    expect(f.links.has(linkKey("src/a.ts#pay", "src/b.ts#save"))).toBe(true);
    expect(f.links.has(linkKey("actor:User", "src/a.ts#pay"))).toBe(false);
  });

  it("keeps a box with no lines and its containers, and nothing else", () => {
    const f = focusOf(v, "src/a.ts#refund");
    expect([...f.boxes].sort()).toEqual(["src", "src/a.ts", "src/a.ts#refund"]);
    expect(f.links.size).toBe(0);
  });
});

describe("the glide", () => {
  // Each box shown in use case "c", and whether it is open.
  const shownIn = (scope: string, ...boxes: [string, boolean][]): Shown => ({ scope, boxes: new Map(boxes) });
  const shown = (...boxes: [string, boolean][]): Shown => shownIn("c", ...boxes);

  it("glides when a box shown before and after opens or closes", () => {
    expect(shouldGlide(shown(["a", false], ["c", false]), shown(["a", false], ["c", true], ["c1", false]))).toBe(true);
    expect(shouldGlide(shown(["a", false], ["c", true], ["c1", false]), shown(["a", false], ["c", false]))).toBe(true);
  });

  it("does not glide on the first layout, or into another use case", () => {
    expect(shouldGlide(shown(), shown(["a", false]))).toBe(false);
    expect(shouldGlide(shown(["a", false]), shown(["x", false], ["y", false]))).toBe(false);
  });

  it("does not glide into another use case that shows a shared box open where this one had it closed", () => {
    // Canvas stays mounted across use cases; their saved cameras snap, and so do the boxes.
    expect(shouldGlide(shownIn("one", ["src", false]), shownIn("two", ["src", true], ["src/a.ts", false]))).toBe(false);
  });

  it("does not glide when a save or a use case keeps the same boxes without opening or closing one", () => {
    // The lines would hide for the glide's length on every save.
    expect(shouldGlide(shown(["a", false], ["b", true]), shown(["a", false], ["b", true]))).toBe(false);
    expect(shouldGlide(shown(["actor:User", false], ["b", false]), shown(["actor:User", false], ["b", false], ["c", false]))).toBe(false);
  });
});

describe("reduced motion", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const prefer = (reduce: boolean): void => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: reduce && q === "(prefers-reduced-motion: reduce)" }));
  };

  it("keeps durations when motion is welcome", () => {
    prefer(false);
    expect(reducedMotion()).toBe(false);
    expect(motionMs(GLIDE_MS)).toBe(GLIDE_MS);
  });

  it("snaps every duration to 0 when reduced motion is asked for", () => {
    prefer(true);
    expect(reducedMotion()).toBe(true);
    expect(motionMs(GLIDE_MS)).toBe(0);
    expect(motionMs(200)).toBe(0);
  });

  it("assumes motion is welcome where it cannot ask", () => {
    vi.stubGlobal("matchMedia", undefined);
    expect(reducedMotion()).toBe(false);
  });
});

describe("a line's state", () => {
  const quiet = { mark: "plain", selected: false, hovered: false, since: undefined } as const;

  it("is still and neutral when nothing is on it", () => {
    expect(lineState(quiet)).toEqual({ arrow: "edge", flows: false });
    expect(lineState({ ...quiet, mark: "faded" })).toEqual({ arrow: "edge", flows: false });
  });

  it("flows, with its arrowhead in the state colour, while traced, selected or hovered", () => {
    expect(lineState({ ...quiet, mark: "datum" })).toEqual({ arrow: "select", flows: true });
    expect(lineState({ ...quiet, selected: true })).toEqual({ arrow: "select", flows: true });
    expect(lineState({ ...quiet, mark: "path" })).toEqual({ arrow: "ink", flows: true });
    expect(lineState({ ...quiet, hovered: true })).toEqual({ arrow: "ink", flows: true });
  });

  it("takes a comparison's colour when nothing else is on it", () => {
    expect(lineState({ ...quiet, since: "added" })).toEqual({ arrow: "add", flows: false });
    expect(lineState({ ...quiet, since: "changed" })).toEqual({ arrow: "amber", flows: false });
    expect(lineState({ ...quiet, since: "changed", selected: true }).arrow).toBe("select");
  });
});
