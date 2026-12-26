// Contrast of the colour pairs the UI draws, in both themes (design: Visual design).
import { describe, expect, it } from "vitest";
import exportRs from "../../../../flowmap-model/src/export.rs?raw";
import tokens from "./tokens.css?raw";

type Theme = "light" | "dark";

/** Every `--name: light-dark(#light, #dark)` in tokens.css. */
function palette(css: string): ReadonlyMap<string, Readonly<Record<Theme, string>>> {
  const found = css.matchAll(/--([\w-]+):\s*light-dark\(\s*(#[0-9a-f]{6})\s*,\s*(#[0-9a-f]{6})\s*\)/gi);
  return new Map([...found].map(([, name, light, dark]) => [name, { light, dark }]));
}

/** WCAG 2 relative luminance of a #rrggbb colour. */
function luminance(hex: string): number {
  const channel = (at: number): number => {
    const v = Number.parseInt(hex.slice(at, at + 2), 16) / 255;
    return v <= 0.040_45 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Text on what it sits on: 4.5:1 (WCAG AA). */
const TEXT: readonly (readonly [string, string])[] = [
  ["ink", "bg"],
  ["ink", "soft"],
  ["ink", "process-tint"],
  ["ink", "store-tint"],
  ["ink", "select-tint"],
  ["mute", "bg"],
  ["mute", "soft"],
  ["mute", "select-tint"],
  ["process", "process-tint"],
  ["store", "store-tint"],
  ["on-actor", "actor"],
  ["select", "bg"],
  ["select", "soft"], // a traced datum's chip in a card
  ["select", "select-tint"], // a traced datum on a selected row or search hit
  ["select", "store-tint"], // a traced datum inside a store
  ["select", "soft"], // a traced datum on a hovered row
  ["red", "bg"],
  ["red", "soft"],
  ["on-signal", "red"],
  ["on-signal", "add"],
  ["on-signal", "amber"],
];

/** Lines, box edges and state marks against the canvas: 3:1 (WCAG 1.4.11). */
const MARKS: readonly (readonly [string, string])[] = [
  ["edge", "bg"],
  ["process", "bg"],
  ["store", "bg"],
  ["actor", "bg"],
  ["select", "bg"],
  ["red", "bg"],
  ["add", "bg"],
  ["amber", "bg"],
  ["amber", "soft"], // the attention mark on a hovered toolbar button
];

const colours = palette(tokens);

describe("contrast", () => {
  it("measures black on white as 21:1", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#777777")).toBe(1);
  });

  it("reads every colour the pairs name from tokens.css", () => {
    const named = new Set([...TEXT, ...MARKS].flat());
    expect([...named].filter((n) => !colours.has(n))).toEqual([]);
  });

  for (const theme of ["light", "dark"] as const) {
    for (const [pairs, min] of [
      [TEXT, 4.5],
      [MARKS, 3],
    ] as const) {
      for (const [fg, bg] of pairs) {
        it(`${theme}: --${fg} on --${bg} is at least ${min}:1`, () => {
          const a = colours.get(fg)?.[theme] ?? "";
          const b = colours.get(bg)?.[theme] ?? "";
          expect(contrast(a, b)).toBeGreaterThanOrEqual(min);
        });
      }
    }
  }
});

describe("the SVG export", () => {
  // export.rs draws in the light theme with its own copy of these colours (`mod ink`).
  const copies = [...exportRs.matchAll(/const ([A-Z_]+): &str = "(#[0-9a-f]{6})";/g)];

  it("copies colours from tokens.css", () => {
    expect(copies.length).toBeGreaterThan(10);
  });

  for (const [, name, hex] of copies) {
    const token = name.toLowerCase().replaceAll("_", "-");
    it(`draws ${name} as --${token} does in the light theme`, () => {
      expect(hex).toBe(colours.get(token)?.light);
    });
  }
});
