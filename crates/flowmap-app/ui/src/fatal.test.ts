import { describe, expect, it } from "vitest";
import { isFatal } from "./fatal";

describe("what the window reports as a failure", () => {
  it("reports errors", () => {
    expect(isFatal("TypeError: x is undefined")).toBe(true);
  });

  it("skips the browser's notice that a resize took more than one frame", () => {
    expect(isFatal("ResizeObserver loop completed with undelivered notifications.")).toBe(false);
    expect(isFatal("ResizeObserver loop limit exceeded")).toBe(false);
  });
});
