import { describe, expect, it } from "vitest";
import type { Rank, SuggestedUseCase } from "../types";
import { groupName, groups, progressLabel, rankLabel, stillChosen } from "./suggest";

const s = (id: string, over: Partial<SuggestedUseCase> = {}): SuggestedUseCase => ({
  id,
  title: id,
  entry: `src/${id}.ts#f`,
  actor: "Client",
  site: null,
  at: `src/${id}.ts:1`,
  package: null,
  added: null,
  ...over,
});
const rank = (actors: string[], queues: number, lines: number): Rank => ({ actors, queues, lines });

describe("groupName", () => {
  it("is the package, else the folder the entry is in", () => {
    expect(groupName(s("a", { package: "@shop/api" }))).toBe("@shop/api");
    expect(groupName(s("a", { at: "apps/web/routes/a.ts:3" }))).toBe("apps/web/routes");
    expect(groupName(s("a", { at: "main.ts:3" }))).toBe("(top folder)");
  });
});

describe("groups", () => {
  it("sorts groups by name and puts the rows that reach most first, small flows last", () => {
    const found = [s("health"), s("users"), s("orders"), s("unranked"), s("billing", { package: "@shop/billing" })];
    const ranks = new Map([
      ["health", rank(["Client"], 0, 1)],
      ["users", rank(["Client", "Database"], 0, 12)],
      ["orders", rank(["Client", "Database", "Queue"], 2, 30)],
    ]);
    const g = groups(found, ranks);
    expect(g.map((x) => x.name)).toEqual(["@shop/billing", "src"]);
    expect(g[1]?.rows.map((r) => r.id)).toEqual(["orders", "users", "unranked", "health"]);
  });

  it("ranks by actors, then queues, then lines, however large the later counts", () => {
    const found = [s("big"), s("queued"), s("huge"), s("wide")];
    const ranks = new Map([
      ["big", rank(["Client", "Database"], 0, 104)],
      ["queued", rank(["Client", "Database"], 1, 3)],
      ["huge", rank(["Client"], 0, 1500)],
      ["wide", rank(["Client", "Database", "OpenAI"], 0, 4)],
    ]);
    expect(groups(found, ranks)[0]?.rows.map((r) => r.id)).toEqual(["wide", "queued", "big", "huge"]);
  });
});

describe("rankLabel", () => {
  it("names the actors reached, the queues and the size, without the one that starts it", () => {
    expect(rankLabel(rank(["Client", "Database", "OpenAI", "Queue"], 3, 42))).toBe("Database · OpenAI · 3 queues, 42 lines");
    expect(rankLabel(rank(["Client"], 0, 1))).toBe("1 line");
    expect(rankLabel(rank(["Queue", "Database"], 1, 5))).toBe("Database · 1 queue, 5 lines");
  });
});

describe("progressLabel", () => {
  it("counts while it runs and says nothing once done", () => {
    expect(progressLabel({ done: 37, total: 215 })).toBe("Analyzing 37/215");
    expect(progressLabel({ done: 215, total: 215 })).toBeNull();
    expect(progressLabel(null)).toBeNull();
  });
});

describe("stillChosen", () => {
  it("keeps the chosen ids still found and not added, in the order chosen", () => {
    const found = [s("a"), s("b", { added: "b-case" }), s("c")];
    expect(stillChosen(["c", "b", "gone", "a"], found)).toEqual(["c", "a"]);
    expect(stillChosen(["a"], null)).toEqual([]);
  });
});
