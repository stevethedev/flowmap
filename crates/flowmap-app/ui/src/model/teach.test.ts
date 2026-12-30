import { describe, expect, it } from "vitest";
import type { Key, Preview, UnknownCall } from "../types";
import { EFFECTS, actorsOf, emptyForm, entryOf, holderOf, previewLines, saveBlock, scopeLabel, unknownOf, whoLabel } from "./teach";
import { box, comparison, view } from "./test-data";

const openai: Key = { module: "openai", function: "OpenAI.responses.create" };
const call: UnknownCall = {
  site: "stage.ts:18",
  box_id: "stage.ts#SummaryStage.handle",
  keys: [openai, { module: "openai", function: "OpenAI.responses.*" }, { module: "openai", function: "OpenAI.*.*" }],
  callee: "this.#client.responses.create",
  args: ["{ input: job.title }"],
  starts: [],
};

const preview = (over: Partial<Preview> = {}): Preview => ({
  view: view(),
  comparison: comparison(),
  covers_origin: true,
  matched_here: 1,
  gaps_before: 0,
  gaps_after: 0,
  ...over,
});

describe("the effects a person picks from", () => {
  it("are written in plain words, and none is chosen at first", () => {
    expect(EFFECTS.map((e) => e.label)).toContain("Sends data out to someone");
    expect(EFFECTS.map((e) => e.label)).toContain("Nothing that matters");
    expect(emptyForm(call).effect).toBeNull();
  });

  it("start from the call's exact key", () => {
    expect(emptyForm(call).key).toEqual(openai);
  });
});

describe("entryOf", () => {
  it("asks for what is missing, one thing at a time", () => {
    const f = emptyForm(call);
    expect(entryOf(f, call)).toEqual({ problem: "Pick what the call does." });
    expect(entryOf({ ...f, effect: "sends" }, call)).toEqual({ problem: "Name who it reaches, in one word: OpenAI, Database." });
    expect(entryOf({ ...f, effect: "sends", actor: "OpenAI" }, call)).toEqual({ problem: "Click the argument it sends." });
  });

  it("refuses an actor of more than one word", () => {
    expect(entryOf({ ...emptyForm(call), effect: "asks", actor: "Open AI" }, call)).toEqual({
      problem: "Name who it reaches, in one word: OpenAI, Database.",
    });
  });

  it("makes the entry each effect stands for, with the chosen key", () => {
    const f = { ...emptyForm(call), key: call.keys[2] ?? openai };
    expect(entryOf({ ...f, effect: "sends", actor: "OpenAI", arg: 0 }, call)).toEqual({
      entry: { kind: "sink", module: "openai", function: "OpenAI.*.*", payload: 0, actor: "OpenAI", target_arg: null },
    });
    expect(entryOf({ ...f, effect: "asks", actor: "OpenAI" }, call)).toEqual({
      entry: { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "OpenAI" },
    });
    expect(entryOf({ ...f, effect: "store", actor: "Database" }, call)).toEqual({
      entry: { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "Database" },
    });
    expect(entryOf({ ...f, effect: "runs" }, call)).toEqual({ entry: { kind: "callback", module: "openai", function: "OpenAI.*.*" } });
    expect(entryOf({ ...f, effect: "chains" }, call)).toEqual({ entry: { kind: "fluent", module: "openai", function: "OpenAI.*.*" } });
    expect(entryOf({ ...f, effect: "nothing" }, call)).toEqual({ entry: { kind: "ignore", module: "openai", function: "OpenAI.*.*" } });
  });

  it("makes an entry point from a call that registers a function, titled from its first argument", () => {
    const job: UnknownCall = { ...call, keys: [{ module: "@acme/jobs", function: "registerJob" }], args: ["'rebuild'", "async () => {}"] };
    const f = { ...emptyForm(job), effect: "registers" as const, actor: "Queue" };
    expect(entryOf(f, job)).toEqual({ problem: "Click the function it registers." });
    expect(entryOf({ ...f, arg: 1 }, job)).toEqual({
      entry: { kind: "entry_point", module: "@acme/jobs", function: "registerJob", handler: 1, title: 0, actor: "Queue" },
    });
    // A function handed first has nothing before it to name it.
    expect(entryOf({ ...f, arg: 0 }, job)).toEqual({
      entry: { kind: "entry_point", module: "@acme/jobs", function: "registerJob", handler: 0, title: null, actor: "Queue" },
    });
    expect(entryOf({ ...f, actor: "" }, job)).toEqual({ problem: "Name who starts it, in one word: Queue, Scheduler." });
    expect(whoLabel("registers")).toBe("Who starts it");
    expect(whoLabel("asks")).toBe("Who it reaches");
  });

  it("drops an argument the call does not have", () => {
    expect(entryOf({ ...emptyForm(call), effect: "sends", actor: "OpenAI", arg: 3 }, call)).toEqual({
      problem: "Click the argument it sends.",
    });
  });
});

describe("scopeLabel", () => {
  it("says how wide a key reaches, with its counts once known", () => {
    expect(scopeLabel(openai, null)).toBe("Only OpenAI.responses.create");
    expect(scopeLabel({ module: "openai", function: "OpenAI.*.*" }, { calls: 23, files: 9, use_cases: 4 })).toBe(
      "Every OpenAI.*.* · 23 calls in 9 files · 4 use cases",
    );
    expect(scopeLabel(openai, { calls: 1, files: 1, use_cases: 1 })).toBe("Only OpenAI.responses.create · 1 call in 1 file · 1 use case");
  });
});

describe("previewLines", () => {
  it("counts what the entry adds and the gaps it closes or opens", () => {
    const cmp = comparison({
      boxes: [{ id: "actor:OpenAI", label: "OpenAI", kind: "actor", change: "added", parent: null }],
      exchanges: [
        { change: "added", id: 1, asker: "a", answerer: "actor:OpenAI", given: [], got: [], was_given: [], was_got: [] },
        { change: "changed", id: 2, asker: "a", answerer: "b", given: [], got: [], was_given: [], was_got: [] },
      ],
    });
    expect(previewLines(preview({ comparison: cmp, gaps_before: 3, gaps_after: 1 }))).toEqual([
      "+1 actor (OpenAI)",
      "+1 line, 1 changed",
      "2 gaps closed",
    ]);
    expect(previewLines(preview({ gaps_before: 0, gaps_after: 1 }))).toEqual(["No change in this view", "1 new gap"]);
  });

  it("counts changed, changed-inside and removed boxes, so no change is said only when nothing differs", () => {
    const cmp = comparison({
      boxes: [{ id: "f", label: "f", kind: "function", change: "removed", parent: null }],
      changed: ["a", "b"],
      inside: ["b", "c"],
    });
    expect(previewLines(preview({ comparison: cmp }))).toEqual(["2 boxes changed", "1 closed box changed inside", "1 box gone"]);
    expect(previewLines(preview({ comparison: comparison({ inside: ["c"] }) }))).toEqual(["1 closed box changed inside"]);
  });
});

describe("saveBlock", () => {
  it("lets an entry be saved only once a preview shows it covers the call", () => {
    expect(saveBlock(null)).toBe("Preview it first.");
    expect(saveBlock(preview({ covers_origin: false, matched_here: 0 }))).toBe("This entry matches no call here: pick a key the call has.");
    expect(saveBlock(preview({ covers_origin: false, matched_here: 2 }))).toBe(
      "This entry misses the call you started from: pick a key the call has.",
    );
    expect(saveBlock(preview())).toBeNull();
  });
});

describe("actorsOf", () => {
  it("offers the actors the view already names, sorted", () => {
    const v = view({
      boxes: [box("actor:Queue", { kind: "actor", label: "Queue" }), box("actor:Database", { kind: "actor", label: "Database" }), box("f")],
    });
    expect(actorsOf(v)).toEqual(["Database", "Queue"]);
  });
});

describe("holderOf", () => {
  it("is the deepest box on screen that holds a box of the code", () => {
    const shown = new Set([".", "a/", "a/b/c.ts", "actor:User"]);
    expect(holderOf("a/b/c.ts#f", shown)).toBe("a/b/c.ts");
    expect(holderOf("a/x.ts#g", new Set([".", "a/"]))).toBe("a/");
    expect(holderOf("store:c.ts#S.x", new Set(["."]))).toBe(".");
    expect(holderOf("a/b/c.ts#f", new Set(["a/b/c.ts#f", "a/b/c.ts"]))).toBe("a/b/c.ts#f");
    expect(holderOf("z.ts#f", new Set(["actor:User"]))).toBeNull();
  });

  it("is a closed group on screen when the group holds the box's folder or file", () => {
    const members: [string, string[]][] = [["group:a/|ui", ["a/b/", "a/x.ts"]]];
    const shown = new Set([".", "a/", "group:a/|ui"]);
    expect(holderOf("a/b/c.ts#f", shown, members)).toBe("group:a/|ui");
    expect(holderOf("a/x.ts#g", shown, members)).toBe("group:a/|ui");
    expect(holderOf("a/y.ts#g", shown, members)).toBe("a/");
    // Open, the group shows what it holds.
    expect(holderOf("a/b/c.ts#f", new Set([...shown, "a/b/"]), members)).toBe("a/b/");
  });
});

describe("unknownOf", () => {
  it("counts the calls Flowmap cannot see into by the box on screen that makes them", () => {
    const v = view({ boxes: [box("."), box("a/b/c.ts"), box("d.ts#g")] });
    const at = (box_id: string, site: string): UnknownCall => ({ ...call, box_id, site });
    const m = unknownOf([at("a/b/c.ts#f", "c.ts:1"), at("a/b/c.ts#h", "c.ts:9"), at("d.ts#g", "d.ts:2")], v);
    expect([...m]).toEqual([
      ["a/b/c.ts", 2],
      ["d.ts#g", 1],
    ]);
    expect(unknownOf(null, v).size).toBe(0);
  });
});
