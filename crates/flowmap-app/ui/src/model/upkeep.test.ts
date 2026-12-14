import { describe, expect, it } from "vitest";
import type { Health } from "../types";
import { attention, attentionLabel, broken, isRepairKey, keyOffers, ofRepairKey, repairKey, siteDiff } from "./upkeep";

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
