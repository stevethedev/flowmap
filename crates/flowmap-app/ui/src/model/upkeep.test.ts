import { describe, expect, it } from "vitest";
import type { Health } from "../types";
import {
  afterRemove,
  afterRemoveSuperseded,
  attention,
  attentionLabel,
  begun,
  broken,
  isRepairKey,
  keyOffers,
  newestOnly,
  repairKey,
  rerunsAfterRepoint,
  restoreIfOwned,
  siteDiff,
  endsOnSave,
  staleRepair,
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
  it("name a candidate by the use case and where it points, as Rust's repair_id does", () => {
    const k = repairKey("nightly-digest", { entry: "now/a.ts#handle", site: null });
    expect(k).toBe("repair:nightly-digest:now/a.ts#handle@");
    expect(repairKey("moved", { entry: "now/b.ts#main", site: "now/b.ts:digest" })).toBe("repair:moved:now/b.ts#main@now/b.ts:digest");
    expect(isRepairKey(k)).toBe(true);
    expect(isRepairKey("get-users")).toBe(false);
  });

  it("stay with their candidate when a check lists the candidates in another order", () => {
    const a = { entry: "now/a.ts#handle", site: null, why: "" };
    const b = { entry: "now/b.ts#main", site: "now/b.ts:digest", why: "" };
    const before = [a, b].map((c) => repairKey("moved", c));
    const after = [b, a].map((c) => repairKey("moved", c));
    expect(after.indexOf(before[0] ?? "")).toBe(1);
    expect(new Set(after)).toEqual(new Set(before));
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
  it("runs one check at a time: asks while one runs make one more, and only its answer is taken", async () => {
    const ask = newestOnly<string>();
    const first = deferred<string>();
    const second = deferred<string>();
    const third = deferred<string>();
    let started = 0;
    const got: string[] = [];
    const take = (s: string): void => {
      got.push(s);
    };
    const asking = (d: { promise: Promise<string> }) => (): Promise<string> => {
      started += 1;
      return d.promise;
    };
    ask.ask(asking(first), take, () => {});
    ask.ask(asking(second), take, () => {});
    ask.ask(asking(third), take, () => {});
    expect(started).toBe(1);
    first.resolve("first");
    await first.promise;
    await Promise.resolve();
    expect(started).toBe(2);
    third.resolve("third");
    await third.promise;
    await Promise.resolve();
    expect(got).toEqual(["third"]);
    expect(started).toBe(2);
  });

  it("fails an ask that throws before its promise, and runs the next", async () => {
    const ask = newestOnly<string>();
    let failed = 0;
    const got: string[] = [];
    ask.ask(
      () => {
        throw new Error("no backend");
      },
      () => {},
      () => {
        failed += 1;
      },
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(failed).toBe(1);
    ask.ask(
      () => Promise.resolve("next"),
      (s) => {
        got.push(s);
      },
      () => {},
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(got).toEqual(["next"]);
  });

  it("drops the pending check too", async () => {
    const ask = newestOnly<string>();
    const first = deferred<string>();
    let started = 0;
    ask.ask(
      () => first.promise,
      () => {},
      () => {},
    );
    ask.ask(
      () => {
        started += 1;
        return Promise.resolve("second");
      },
      () => {},
      () => {},
    );
    ask.drop();
    first.resolve("first");
    await first.promise;
    await Promise.resolve();
    expect(started).toBe(0);
  });
});

describe("after a use case is removed", () => {
  const cases = (...ids: string[]): { id: string }[] => ids.map((id) => ({ id }));

  it("keeps the system view on screen, to be drawn again, while the picker still offers it", () => {
    expect(afterRemove(cases("a", "b", "c"), cases("b", "c"), "__system__", true)).toEqual({ kind: "system" });
    // One use case left: the picker offers no system view, so the one left is shown.
    expect(afterRemove(cases("a", "b"), cases("b"), "__system__", true)).toEqual({ kind: "run", id: "b" });
    expect(afterRemove(cases("a"), cases(), "__system__", true)).toEqual({ kind: "none" });
  });

  it("shows its neighbour when it was on screen, and stays on another", () => {
    expect(afterRemove(cases("a", "b"), cases("b"), "a", false)).toEqual({ kind: "run", id: "b" });
    expect(afterRemove(cases("a", "b"), cases("a"), "a", false)).toEqual({ kind: "stay" });
    expect(afterRemove(cases("a"), cases(), "a", false)).toEqual({ kind: "none" });
  });

  it("leaves a canvas taken meanwhile, unless it is a system view the picker no longer offers", () => {
    // Another use case, or the system view with two or more left, was picked while the removal ran: it stays.
    expect(afterRemoveSuperseded(cases("b"), false)).toBeNull();
    expect(afterRemoveSuperseded(cases("b", "c"), true)).toBeNull();
    // The system view picked meanwhile, with one left: that one is shown; with none, nothing.
    expect(afterRemoveSuperseded(cases("b"), true)).toEqual({ kind: "run", id: "b" });
    expect(afterRemoveSuperseded(cases(), true)).toEqual({ kind: "none" });
  });
});

describe("after a use case is re-pointed", () => {
  it("runs it again unless only another use case's key changed", () => {
    expect(rerunsAfterRepoint({ kind: "candidate", id: "repair:a:x.ts#f@" }, "a", "b")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "box", id: "x.ts#f" }, "a", "b")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "key" }, "a", "a")).toBe(true);
    expect(rerunsAfterRepoint({ kind: "key" }, "a", "b")).toBe(false);
  });
});

describe("staleRepair", () => {
  const offered = health("digest", { problem: "x", candidates: [{ entry: "now/a.ts#main", site: null, why: "moved" }] });
  const key = repairKey("digest", { entry: "now/a.ts#main", site: null });

  it("is a tried repair the check no longer offers, as Rust's stale_repair says", () => {
    expect(staleRepair(key, [health("digest")])).toBe(true);
    expect(staleRepair(key, [])).toBe(true);
  });

  it("is not one still offered, a tried suggestion, or nothing tried", () => {
    expect(staleRepair(key, [offered])).toBe(false);
    expect(staleRepair("suggestion-1", [])).toBe(false);
    expect(staleRepair(null, [])).toBe(false);
  });
});

describe("begun", () => {
  it("owns the project until another opens, and the canvas until another use case runs too", () => {
    const counters = { runs: { current: 1 }, projects: { current: 1 } };
    const mine = begun(counters);
    expect([mine.project(), mine.canvas()]).toEqual([true, true]);
    counters.runs.current = 2;
    expect([mine.project(), mine.canvas()]).toEqual([true, false]);
    counters.projects.current = 2;
    expect([mine.project(), mine.canvas()]).toEqual([false, false]);
    expect(begun(counters).canvas()).toBe(true);
  });
});

describe("restoreIfOwned", () => {
  const counters = (): { runs: { current: number }; projects: { current: number } } => ({ runs: { current: 1 }, projects: { current: 1 } });

  it("does not call Back once another use case ran", async () => {
    const c = counters();
    const mine = begun(c);
    c.runs.current = 2;
    let called = false;
    const back = (): Promise<boolean> => {
      called = true;
      return Promise.resolve(true);
    };
    expect(await restoreIfOwned(mine, back)).toBe(false);
    expect(called).toBe(false);
  });

  it("is true only when Back brought the diagram back and the canvas is still owned", async () => {
    const c = counters();
    expect(await restoreIfOwned(begun(c), () => Promise.resolve(true))).toBe(true);
    // A try started meanwhile: Back did nothing, so what waited for it must not happen.
    expect(await restoreIfOwned(begun(c), () => Promise.resolve(false))).toBe(false);
    const mine = begun(c);
    const runDuringBack = (): Promise<boolean> => {
      c.runs.current += 1;
      return Promise.resolve(true);
    };
    expect(await restoreIfOwned(mine, runDuringBack)).toBe(false);
  });

  it("goes on after a Back that failed while the canvas is still owned", async () => {
    const c = counters();
    expect(await restoreIfOwned(begun(c), () => Promise.reject(new Error("gone")))).toBe(true);
    const mine = begun(c);
    const failAfterRun = (): Promise<boolean> => {
      c.runs.current += 1;
      return Promise.reject(new Error("gone"));
    };
    expect(await restoreIfOwned(mine, failAfterRun)).toBe(false);
  });
});

describe("endsOnSave", () => {
  const key = repairKey("digest", { entry: "now/a.ts#main", site: null });

  it("is a repair on the canvas or on its way, whether or not the check still offers it", () => {
    expect(endsOnSave(key, null)).toBe(true);
    expect(endsOnSave(null, key)).toBe(true);
    expect(endsOnSave("suggestion-1", key)).toBe(true);
  });

  it("is not a tried suggestion or nothing tried", () => {
    expect(endsOnSave("suggestion-1", null)).toBe(false);
    expect(endsOnSave(null, "suggestion-1")).toBe(false);
    expect(endsOnSave(null, null)).toBe(false);
  });
});
