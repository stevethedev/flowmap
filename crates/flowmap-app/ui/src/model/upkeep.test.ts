import { describe, expect, it } from "vitest";
import type { Health } from "../types";
import {
  afterRemove,
  attention,
  attentionLabel,
  broken,
  isRepairKey,
  keyOffers,
  newestOnly,
  ofRepairKey,
  repairKey,
  rerunsAfterRepoint,
  siteDiff,
} from "./upkeep";

const health = (id: string, over: Partial<Health> = {}): Health => ({
  id,
  entry: "jobs.ts#main",
  site: null,
  problem: null,
  candidates: [],
  key_site: null,
  ...over,
});

describe("which use cases need attention", () => {
  it("are the broken ones, said as a count", () => {
    const all = [health("a"), health("b", { problem: "old.ts is not in the folder" }), health("c", { problem: "x" })];
    expect(broken(all).map((h) => h.id)).toEqual(["b", "c"]);
    expect(attentionLabel(2)).toBe("2 use cases need attention");
    expect(attentionLabel(1)).toBe("1 use case needs attention");
  });

  it("offer a key site only for a use case that works", () => {
    const all = [health("a", { key_site: "jobs.ts:digest", site: "jobs.ts:4" }), health("b", { problem: "x", key_site: "y" })];
    expect(keyOffers(all).map((h) => h.id)).toEqual(["a"]);
  });
});

describe("attention", () => {
  it("names the broken first, then the offers, and nothing when all is well", () => {
    expect(attention([health("a")])).toBeNull();
    expect(attention([health("a", { problem: "x" }), health("b", { key_site: "k" })])).toBe("1 use case needs attention");
    expect(attention([health("b", { key_site: "k" })])).toBe("1 line site could be a key site");
    expect(attention([health("b", { key_site: "k" }), health("c", { key_site: "k" })])).toBe("2 line sites could be key sites");
  });
});

describe("siteDiff", () => {
  it("shows the lines of use-cases.toml that change", () => {
    expect(siteDiff("jobs.ts:4", "jobs.ts:digest")).toEqual(['- site = "jobs.ts:4"', '+ site = "jobs.ts:digest"']);
    expect(siteDiff(null, "a.ts:x")).toEqual(['+ site = "a.ts:x"']);
    expect(siteDiff('a.ts:"q"', null)).toEqual(['- site = "a.ts:\\"q\\""']);
  });
});

describe("repair keys", () => {
  it("name a candidate of a use case in a try, and read back", () => {
    const k = repairKey("nightly-digest", 2);
    expect(isRepairKey(k)).toBe(true);
    expect(isRepairKey("get-users")).toBe(false);
    expect(ofRepairKey(k)).toEqual({ useCase: "nightly-digest", nth: 2 });
    expect(ofRepairKey("repair:x")).toBeNull();
    expect(ofRepairKey("repair:x:y")).toBeNull();
  });
});

describe("checking again", () => {
  const deferred = <T>(): { promise: Promise<T>; resolve: (t: T) => void; reject: (e: unknown) => void } => {
    let resolve: (t: T) => void = () => {};
    let reject: (e: unknown) => void = () => {};
    const promise = new Promise<T>((ok, no) => {
      resolve = ok;
      reject = no;
    });
    return { promise, resolve, reject };
  };

  it("takes only the newest answer: an older check that ends late is dropped", async () => {
    const ask = newestOnly<string>();
    const older = deferred<string>();
    const newer = deferred<string>();
    const got: string[] = [];
    const take = (s: string): void => {
      got.push(s);
    };
    const fail = (): void => {
      got.push("failed");
    };
    ask.ask(() => older.promise, take, fail);
    ask.ask(() => newer.promise, take, fail);
    newer.resolve("new");
    older.resolve("old");
    await Promise.all([older.promise, newer.promise]);
    await Promise.resolve();
    expect(got).toEqual(["new"]);
  });

  it("drops a failure that is not the newest, and every answer once dropped", async () => {
    const ask = newestOnly<string>();
    const older = deferred<string>();
    const newer = deferred<string>();
    const got: string[] = [];
    const take = (s: string): void => {
      got.push(s);
    };
    const fail = (): void => {
      got.push("failed");
    };
    ask.ask(() => older.promise, take, fail);
    ask.ask(() => newer.promise, take, fail);
    older.reject(new Error("gone"));
    await older.promise.catch(() => {});
    await Promise.resolve();
    expect(got).toEqual([]);
    ask.drop();
    newer.resolve("new");
    await newer.promise;
    await Promise.resolve();
    expect(got).toEqual([]);
  });
});

describe("after a use case is removed", () => {
  const cases = (...ids: string[]): { id: string }[] => ids.map((id) => ({ id }));

  it("keeps the system view on screen, to be drawn again", () => {
    expect(afterRemove(cases("a", "b"), cases("b"), "__system__", true)).toEqual({ kind: "system" });
  });

  it("shows its neighbour when it was on screen, and stays on another", () => {
    expect(afterRemove(cases("a", "b"), cases("b"), "a", false)).toEqual({ kind: "run", id: "b" });
    expect(afterRemove(cases("a", "b"), cases("a"), "a", false)).toEqual({ kind: "stay" });
    expect(afterRemove(cases("a"), cases(), "a", false)).toEqual({ kind: "none" });
  });
});

describe("after a use case is re-pointed", () => {
  it("runs it again unless only another use case's key changed", () => {
    expect(rerunsAfterRepoint({ kind: "candidate", nth: 0 }, "a", "b")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "box", id: "x.ts#f" }, "a", "b")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "key" }, "a", "a")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "key" }, "a", "b")).toBe(false);
  });
});
