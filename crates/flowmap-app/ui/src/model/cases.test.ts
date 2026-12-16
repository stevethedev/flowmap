import { describe, expect, it } from "vitest";
import { afterRemoving, isSuperseded, mustRun, systemStatus } from "./cases";

const list = (...ids: string[]): { id: string }[] => ids.map((id) => ({ id }));

describe("afterRemoving", () => {
  it("keeps the case shown while it is still there", () => {
    expect(afterRemoving(list("a", "b"), list("b", "a", "c"), "a")).toBe("a");
  });

  it("moves to the next case that is left, else the one before", () => {
    expect(afterRemoving(list("a", "b", "c", "d"), list("a", "d"), "b")).toBe("d");
    expect(afterRemoving(list("a", "b", "c"), list("a", "b"), "c")).toBe("b");
  });

  it("falls back to the first case left when none of the old ones is", () => {
    expect(afterRemoving(list("a"), list("b"), "a")).toBe("b");
    expect(afterRemoving(list("a", "b"), list("x"), "a")).toBe("x");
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

describe("systemStatus", () => {
  it("counts the use case boxes", () => {
    const boxes = [{ kind: "usecase" }, { kind: "actor" }, { kind: "usecase" }] as const;
    expect(systemStatus({ boxes })).toBe("System · 2 use cases · open one to see its own diagram");
    expect(systemStatus({ boxes: [] })).toBe("System · 0 use cases · open one to see its own diagram");
  });
});

describe("isSuperseded", () => {
  it("knows the error of a run a newer one replaced", () => {
    expect(isSuperseded("superseded by a newer analysis")).toBe(true);
  });

  it("is false for any other error", () => {
    expect(isSuperseded("no project is open")).toBe(false);
    expect(isSuperseded(new Error("superseded by a newer analysis"))).toBe(false);
    expect(isSuperseded(undefined)).toBe(false);
  });
});

describe("mustRun", () => {
  it("leaves the case shown to the backend's own re-run", () => {
    expect(mustRun(list("a", "b"), "a", "a")).toBe(false);
  });

  it("runs another case", () => {
    expect(mustRun(list("a", "b"), "a", "b")).toBe(true);
    expect(mustRun([], "", "x")).toBe(true);
  });

  it("runs a case not in the old list even when its id matches", () => {
    expect(mustRun([], "a", "a")).toBe(true);
    expect(mustRun(list("b"), "a", "a")).toBe(true);
  });

  it("runs nothing when no case is left", () => {
    expect(mustRun(list("a"), "a", "")).toBe(false);
  });
});
