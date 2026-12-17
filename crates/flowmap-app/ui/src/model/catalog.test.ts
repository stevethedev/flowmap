import { describe, expect, it } from "vitest";
import type { CatalogRow, CatalogUse } from "../types";
import { callOf, entryName, formOf, groups, isStale, provenanceLine, siteOf, useLabel } from "./catalog";
import { entryOf } from "./teach";

const row = (over: Partial<CatalogRow> = {}): CatalogRow => ({
  kind: "exchange",
  index: 0,
  module: "openai",
  function: "OpenAI.*.*",
  teach: { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "OpenAI" },
  text: '# Taught at stage.ts:18\n[[exchange]]\nmodule = "openai"',
  builtin: false,
  ...over,
});
const use = (r: Partial<CatalogRow>, calls: number | null = 1, cases: number | null = 1): CatalogUse => ({
  row: row(r),
  calls,
  use_cases: cases,
});

describe("isStale", () => {
  it("is a project entry no use case applied, once every use case ran", () => {
    expect(isStale(use({}, 0, 0), true)).toBe(true);
    expect(isStale(use({}, 0, 0), false)).toBe(false);
    expect(isStale(use({}, 2, 1), true)).toBe(false);
    expect(isStale(use({ builtin: true }, 0, 0), true)).toBe(false);
    expect(isStale(use({ kind: "mutator", teach: null }, null, null), true)).toBe(false);
  });
});

describe("useLabel", () => {
  it("counts calls and use cases, or says the walk does not count the kind", () => {
    expect(useLabel(use({}, 3, 2), true)).toBe("3 calls · 2 use cases");
    expect(useLabel(use({}, 0, 0), true)).toBe("Stale: no call in any use case");
    expect(useLabel(use({}, 0, 0), false)).toBe("No call in the use cases that ran");
    expect(useLabel(use({ builtin: true }, 0, 0), true)).toBe("No call in any use case");
    expect(useLabel(use({ kind: "mutator" }, null, null), true)).toBe("Not counted");
  });
});

describe("entryName", () => {
  it("is the entry's function, or a mutator's methods as its text names them", () => {
    expect(entryName(row())).toBe("OpenAI.*.*");
    const mutator = (text: string): CatalogRow => row({ kind: "mutator", module: "", function: "", teach: null, text });
    expect(entryName(mutator('# Arrays\n[[mutator]]\nmethods = ["push", "pop"]'))).toBe("mutator push, pop");
    expect(entryName(mutator("[[mutator]]\nmethods = [\n  'draw',\n]"))).toBe("mutator draw");
    expect(entryName(mutator("[[mutator]]"))).toBe("mutator");
  });
});

describe("groups", () => {
  const entries = [
    use({ module: "openai", function: "OpenAI.*.*" }, 0, 0),
    use({ kind: "ignore", index: 0, module: "clsx", function: "default" }, 4, 2),
    use({ kind: "sink", index: 1, module: "openai", function: "OpenAI.files.create" }, 1, 1),
    use({ builtin: true, module: "fastify", function: "FastifyReply.send" }, 2, 1),
  ];

  it("puts the project's entries by package, packages sorted, built-ins apart", () => {
    const g = groups(entries, true, "all");
    expect(g.ours.map((p) => [p.module, p.entries.length])).toEqual([
      ["clsx", 1],
      ["openai", 2],
    ]);
    expect(g.builtin.map((p) => p.module)).toEqual(["fastify"]);
  });

  it("filters to stale or dismissed entries", () => {
    expect(groups(entries, true, "stale").ours.flatMap((p) => p.entries.map((e) => e.row.function))).toEqual(["OpenAI.*.*"]);
    expect(groups(entries, true, "dismissed").ours.flatMap((p) => p.entries.map((e) => e.row.function))).toEqual(["default"]);
    expect(groups(entries, true, "stale").builtin).toEqual([]);
  });
});

describe("siteOf", () => {
  it("reads the call an entry was taught at from its comment", () => {
    expect(siteOf(row())).toBe("stage.ts:18");
    expect(siteOf(row({ text: "[[ignore]]" }))).toBe("");
  });
});

describe("editing an entry", () => {
  it("fills the form from the entry, so the same choices make it again", () => {
    for (const teach of [
      { kind: "sink", module: "m", function: "f", payload: 1, actor: "Mail", target_arg: null },
      { kind: "exchange", module: "m", function: "f", actor: "OpenAI" },
      { kind: "callback", module: "m", function: "f" },
      { kind: "fluent", module: "m", function: "f" },
      { kind: "ignore", module: "m", function: "f" },
      { kind: "entry_point", module: "m", function: "f", handler: 1, title: 0, actor: "Queue" },
      // Written by hand: a title that is not the first argument is kept.
      { kind: "entry_point", module: "m", function: "f", handler: 0, title: 2, actor: "Scheduler" },
    ] as const) {
      const r = row({ kind: teach.kind, module: "m", function: "f", teach });
      const call = callOf(r);
      expect(entryOf(formOf(teach), call)).toEqual({ entry: teach });
    }
  });

  it("keeps a sink's target argument, and a sink with no actor stays without one", () => {
    for (const teach of [
      { kind: "sink", module: "*", function: "dispatch", payload: 1, actor: "Queue", target_arg: 0 },
      { kind: "sink", module: "fastify", function: "FastifyReply.send", payload: 0, actor: null, target_arg: null },
    ] as const) {
      expect(entryOf(formOf(teach), callOf(row({ kind: "sink", teach })))).toEqual({ entry: teach });
    }
  });

  it("keeps a sink's options argument, so an edited schedule sink still schedules", () => {
    const teach = {
      kind: "sink",
      module: "bullmq",
      function: "Queue.add",
      payload: 1,
      actor: "Queue",
      target_arg: null,
      repeat_arg: 2,
    } as const;
    expect(entryOf(formOf(teach), callOf(row({ kind: "sink", teach })))).toEqual({ entry: teach });
  });

  it("offers no more arguments than the catalog allows, whatever index an entry names", () => {
    const teach = { kind: "sink", module: "m", function: "f", payload: 1e9, actor: "Mail", target_arg: null } as const;
    const call = callOf(row({ kind: "sink", teach }));
    expect(call.args.length).toBe(65);
    const last = { ...teach, payload: 64 };
    expect(entryOf(formOf(last), callOf(row({ kind: "sink", teach: last })))).toEqual({ entry: last });
    expect("problem" in entryOf(formOf(teach), call)).toBe(true);
    expect(() => callOf(row({ kind: "sink", teach: { ...teach, payload: 4294967295 } }))).not.toThrow();
  });

  it("offers no more arguments than the catalog allows for an entry point too, whatever handler it names", () => {
    const teach = { kind: "entry_point", module: "m", function: "f", handler: 1e9, title: null, actor: "Queue" } as const;
    const call = callOf(row({ kind: "entry_point", teach }));
    expect(call.args.length).toBe(65);
    const last = { ...teach, handler: 64 };
    expect(entryOf(formOf(last), callOf(row({ kind: "entry_point", teach: last })))).toEqual({ entry: last });
    expect("problem" in entryOf(formOf(teach), call)).toBe(true);
    expect(() => callOf(row({ kind: "entry_point", teach: { ...teach, handler: 4294967295 } }))).not.toThrow();
  });

  it("offers the arguments by place, since no call is at hand", () => {
    const teach = { kind: "sink", module: "m", function: "f", payload: 4, actor: "Mail", target_arg: null } as const;
    const call = callOf(row({ kind: "sink", teach }));
    expect(call.args).toHaveLength(5);
    expect(call.args[0]).toBe("argument 1");
    expect(call.keys).toEqual([{ module: "openai", function: "OpenAI.*.*" }]);
    expect(call.site).toBe("stage.ts:18");
  });
});

describe("provenanceLine", () => {
  it("names the entry and whose it is", () => {
    const hit = { site: "a.ts:1", kind: "exchange", module: "openai", function: "OpenAI.*.*", box_id: "b" };
    expect(provenanceLine({ hit, builtin: false })).toBe("exchange openai OpenAI.*.* (this project)");
    expect(provenanceLine({ hit, builtin: true })).toBe("exchange openai OpenAI.*.* (built in)");
  });
});
