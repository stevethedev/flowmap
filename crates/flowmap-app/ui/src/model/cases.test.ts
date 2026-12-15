import { describe, expect, it } from "vitest";
import { afterRemoving } from "./cases";

const list = (...ids: string[]): { id: string }[] => ids.map((id) => ({ id }));

describe("afterRemoving", () => {
  it("keeps the case shown while it is still there", () => {
    expect(afterRemoving(list("a", "b"), list("b", "a", "c"), "a")).toBe("a");
  });

  it("moves to the next case that is left, else the one before", () => {
    expect(afterRemoving(list("a", "b", "c", "d"), list("a", "d"), "b")).toBe("d");
    expect(afterRemoving(list("a", "b", "c"), list("a", "b"), "c")).toBe("b");
  });

  it("is null when no case is left", () => {
    expect(afterRemoving(list("a"), [], "a")).toBeNull();
  });

  it("takes the first case left when the shown one was not in the old list", () => {
    expect(afterRemoving([], list("x", "y"), "gone")).toBe("x");
  });

  it("starts on the first case when none was shown", () => {
    expect(afterRemoving([], list("x", "y"), "")).toBe("x");
    expect(afterRemoving([], [], "")).toBeNull();
  });
});
