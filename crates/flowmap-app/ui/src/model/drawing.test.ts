import { describe, expect, it } from "vitest";
import { claim, claimSystem, openedScreen, peek, sameScreen, savePaused } from "./drawing";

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

describe("sameScreen", () => {
  it("stays current while the redraw is the newest, no draw took the canvas and the same project and use case are on screen", () => {
    const drawing = { current: 0 };
    const shown = { current: { project: "a", useCase: "one" } };
    let newest = true;
    const current = sameScreen(drawing, shown, () => newest);
    expect(current()).toBe(true);
    newest = false;
    expect(current()).toBe(false);
  });

  it("gives way to a use case picked while the redraw is on its way", () => {
    const drawing = { current: 0 };
    const shown = { current: { project: "a", useCase: "one" } };
    const current = sameScreen(drawing, shown, () => true);
    shown.current = { ...shown.current, useCase: "two" };
    claim(drawing);
    expect(current()).toBe(false);
  });

  it("gives way to a draw that took the canvas, or another project, even on the same use case", () => {
    const drawing = { current: 0 };
    const shown = { current: { project: "a", useCase: "one" } };
    const drawn = sameScreen(drawing, shown, () => true);
    claim(drawing);
    expect(drawn()).toBe(false);
    const moved = sameScreen(drawing, shown, () => true);
    shown.current = { project: "b", useCase: "one" };
    expect(moved()).toBe(false);
  });
});

describe("openedScreen", () => {
  it("keeps a redraw current across a rename, which replaces the project object of the same open", () => {
    const drawing = { current: 0 };
    const opens = { current: 1 };
    const shown = { current: { project: { name: "p", cases: ["Old"] }, useCase: "one" } };
    const current = sameScreen(drawing, openedScreen(opens, shown), () => true);
    shown.current = { ...shown.current, project: { name: "p", cases: ["New"] } };
    expect(current()).toBe(true);
  });

  it("lets a box toggle's layout go once the last use case is removed and the canvas taken", () => {
    const drawing = { current: 0 };
    const opens = { current: 1 };
    const shown = { current: { project: {}, useCase: "case" } };
    const toggle = sameScreen(drawing, openedScreen(opens, shown), () => true);
    expect(toggle()).toBe(true);
    shown.current = { ...shown.current, useCase: "" };
    claim(drawing);
    expect(toggle()).toBe(false);
  });

  it("still gives way to another project opened, or another use case", () => {
    const drawing = { current: 0 };
    const opens = { current: 1 };
    const shown = { current: { project: "a", useCase: "one" } };
    const opened = sameScreen(drawing, openedScreen(opens, shown), () => true);
    opens.current += 1;
    expect(opened()).toBe(false);
    const picked = sameScreen(drawing, openedScreen(opens, shown), () => true);
    shown.current = { ...shown.current, useCase: "two" };
    expect(picked()).toBe(false);
  });
});

describe("savePaused", () => {
  const calm = { tried: false, previewing: false, busy: false, redrawing: false, redrawingSystem: false, leftover: false };

  it("lets saving go only when nothing else is on screen or on its way", () => {
    expect(savePaused(calm)).toBe(false);
    for (const k of Object.keys(calm) as (keyof typeof calm)[]) expect(savePaused({ ...calm, [k]: true })).toBe(true);
  });

  it("holds while a dropped try's diagram is still on screen, after every redraw settled", () => {
    expect(savePaused({ ...calm, leftover: true })).toBe(true);
  });
});
