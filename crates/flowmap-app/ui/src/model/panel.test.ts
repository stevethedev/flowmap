import { describe, expect, it } from "vitest";
import tauri from "../../../tauri.conf.json";
import { CANVAS_MIN, PANEL, clampWidth, readPanel, shownWidth, widthForDrag, widthForKey } from "./panel";

describe("the side panel's width", () => {
  it("leaves the canvas its room beside the narrowest panel in the smallest window the app allows", () => {
    const smallest = Math.min(...tauri.app.windows.map((w) => w.minWidth));
    expect(smallest - shownWidth(PANEL.min, smallest)).toBeGreaterThanOrEqual(CANVAS_MIN);
  });

  it("stays between its narrowest and widest", () => {
    expect(clampWidth(10)).toBe(PANEL.min);
    expect(clampWidth(5000)).toBe(PANEL.max);
    expect(clampWidth(400.4)).toBe(400);
  });

  it("widens with Left, narrows with Right, and goes to the ends with Home and End", () => {
    expect(widthForKey(360, "ArrowLeft")).toBe(360 + PANEL.step);
    expect(widthForKey(360, "ArrowRight")).toBe(360 - PANEL.step);
    expect(widthForKey(PANEL.max, "ArrowLeft")).toBe(PANEL.max);
    expect(widthForKey(PANEL.min, "ArrowRight")).toBe(PANEL.min);
    expect(widthForKey(360, "Home")).toBe(PANEL.min);
    expect(widthForKey(360, "End")).toBe(PANEL.max);
    expect(widthForKey(360, "a")).toBeNull();
  });

  it("grows as the pointer drags left, within its bounds", () => {
    expect(widthForDrag(360, 1000, 960)).toBe(400);
    expect(widthForDrag(360, 1000, 1100)).toBe(PANEL.min);
    expect(widthForDrag(360, 1000, 0)).toBe(PANEL.max);
  });
});

describe("the side panel's saved state", () => {
  it("starts shown at its start width with nothing saved", () => {
    expect(readPanel(null)).toEqual({ width: PANEL.start, shown: true });
  });

  it("reads what was saved, clamping the width", () => {
    expect(readPanel('{"width":420,"shown":false}')).toEqual({ width: 420, shown: false });
    expect(readPanel('{"width":9999,"shown":true}')).toEqual({ width: PANEL.max, shown: true });
  });

  it("ignores anything it cannot read", () => {
    for (const bad of ["not json", "null", "[]", '"x"', '{"width":"wide","shown":"yes"}', '{"width":null}']) {
      expect(readPanel(bad)).toEqual({ width: PANEL.start, shown: true });
    }
  });
});

describe("the side panel's width in this window", () => {
  it("is the saved width where the window has room for it", () => {
    expect(shownWidth(640, 1400)).toBe(640);
  });

  it("leaves the canvas 400px in a narrow window, but is never narrower than the panel's least", () => {
    expect(shownWidth(640, 720)).toBe(320);
    expect(shownWidth(360, 600)).toBe(PANEL.min);
  });
});
