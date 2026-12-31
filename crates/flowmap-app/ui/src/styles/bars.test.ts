// The toolbar's middling layout (bars.css) must fit just above the narrow width, where nothing has folded yet.
import { describe, expect, it } from "vitest";
import { NARROW } from "../hooks/useNarrow";
import bars from "./bars.css?raw";

/** The narrow width in pixels, from the hook's media query. */
const NARROW_PX = Number(/max-width: (\d+)px/.exec(NARROW)?.[1]);

/**
 * The widest the actions get in the middling layout, measured in Chrome with a commit chosen in Compare
 * (the modes, the Compare chip, the hairline, Diagnostics, Export, More, the panel and their gaps).
 */
const ACTIONS_PX = 499;

/** The brand, the project's folder, the separator and a use case still worth reading (about 110 px). */
const START_NEEDS_PX = 212;

/**
 * The start column's icon buttons beside the use case, each a control and a gap: Rename or remove (⋯),
 * and the use cases that need attention, whose words fold away here as Export's do.
 */
const START_ICONS_PX = 2 * (32 + 8);

/** The toolbar's padding and its two column gaps in the middling layout. */
const CHROME_PX = 12 + 16 + 2 * 8;

/** The pixel minimums of the toolbar's columns in the rule under `@media (max-width: <width>px)`. */
function columnMinimums(css: string, width: number): number[] {
  const block = css.split(`@media (max-width: ${String(width)}px)`)[1] ?? "";
  const columns = /\.toolbar\s*\{[^}]*grid-template-columns:\s*([^;]+);/.exec(block)?.[1] ?? "";
  return [...columns.matchAll(/minmax\((\d+)px/g)].map(([, px]) => Number(px));
}

describe("the toolbar's middling layout", () => {
  it("folds at the hook's narrow width", () => {
    expect(bars).toContain(`@media ${NARROW}`);
  });

  it("leaves the actions and a readable use case room just above the narrow width, with a commit chosen", () => {
    const [start = 0, search = 0, ...rest] = columnMinimums(bars, 1100);
    expect(rest).toEqual([]);
    expect(Math.max(start, START_NEEDS_PX) + search + ACTIONS_PX + CHROME_PX).toBeLessThanOrEqual(NARROW_PX + 1);
  });

  it("leaves the use case's ⋯ and the attention button room too, with a commit chosen", () => {
    const [start = 0, search = 0] = columnMinimums(bars, 1100);
    expect(Math.max(start, START_NEEDS_PX + START_ICONS_PX) + search + ACTIONS_PX + CHROME_PX).toBeLessThanOrEqual(NARROW_PX + 1);
  });
});

describe("the toolbar's menus", () => {
  /** The declarations of the top-level `.menu { … }` rule. */
  const menu = /\n\.menu\s*\{([^}]*)\}/.exec(bars)?.[1] ?? "";

  it("are as wide as their longest item, not bounded by the button that opens them", () => {
    expect(menu).toMatch(/\bwidth:\s*max-content;/);
  });

  it("never grow wider than the window", () => {
    expect(menu).toMatch(/max-width:\s*calc\(100vw - \d+px\);/);
  });
});
