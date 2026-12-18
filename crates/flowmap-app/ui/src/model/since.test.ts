import { describe, expect, it } from "vitest";
import { comparable, marksUnknown } from "./since";

describe("comparable", () => {
  it("compares a use case's own diagram, not the system view nor a tried suggestion", () => {
    expect(comparable({ useCase: "decide", inSystem: false, tried: null })).toBe(true);
    expect(comparable({ useCase: "", inSystem: false, tried: null })).toBe(false);
    expect(comparable({ useCase: "system", inSystem: true, tried: null })).toBe(false);
    expect(comparable({ useCase: "decide", inSystem: false, tried: "users" })).toBe(false);
  });
});

describe("marksUnknown", () => {
  it("marks unknown calls on the analyzed diagram only, not on a preview or a tried suggestion", () => {
    expect(marksUnknown({ previewing: false, tried: null })).toBe(true);
    expect(marksUnknown({ previewing: true, tried: null })).toBe(false);
    expect(marksUnknown({ previewing: false, tried: "users" })).toBe(false);
  });
});
