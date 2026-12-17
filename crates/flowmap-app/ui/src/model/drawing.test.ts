import { describe, expect, it } from "vitest";
import { claim, claimSystem, peek } from "./drawing";

describe("claim", () => {
  it("keeps only the newest draw current", () => {
    const drawing = { current: 0 };
    const first = claim(drawing);
    expect(first()).toBe(true);
    const second = claim(drawing);
    expect(first()).toBe(false);
    expect(second()).toBe(true);
  });
});

describe("claimSystem", () => {
  it("leaves a use case's run current when the system view is not on screen", () => {
    const drawing = { current: 0 };
    const run = claim(drawing);
    expect(claimSystem(drawing, () => false)).toBeNull();
    expect(run()).toBe(true);
  });

  it("takes the canvas from earlier draws while the system view is on screen", () => {
    const drawing = { current: 0 };
    const run = claim(drawing);
    let onSystem = true;
    const redraw = claimSystem(drawing, () => onSystem);
    expect(redraw?.()).toBe(true);
    expect(run()).toBe(false);
    onSystem = false;
    expect(redraw?.()).toBe(false);
  });

  it("gives way to a newer draw", () => {
    const drawing = { current: 0 };
    const redraw = claimSystem(drawing, () => true);
    claim(drawing);
    expect(redraw?.()).toBe(false);
  });
});

describe("peek", () => {
  it("stays current until a draw takes the canvas, and takes it from no draw itself", () => {
    const drawing = { current: 0 };
    const run = claim(drawing);
    const still = peek(drawing);
    expect(still()).toBe(true);
    expect(run()).toBe(true);
    claim(drawing);
    expect(still()).toBe(false);
  });
});
