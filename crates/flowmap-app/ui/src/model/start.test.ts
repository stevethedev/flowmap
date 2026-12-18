import { describe, expect, it } from "vitest";
import type { UnknownCall } from "../types";
import { actorChoices, canStart, canStartOn, draftFor, startProblem, startsOf } from "./start";
import { box, view } from "./test-data";

const call = (starts: UnknownCall["starts"]): UnknownCall => ({
  site: "worker.ts:7",
  box_id: "worker.ts#main",
  keys: [{ module: "bullish", function: "process" }],
  callee: "queue.process",
  args: ['"digest"', "async (job) => { … }"],
  starts,
});

describe("where a use case can start", () => {
  it("is a function's box, not a file or an actor", () => {
    expect(canStart(box("a.ts#f"))).toBe(true);
    expect(canStart(box("a.ts", { kind: "file" }))).toBe(false);
    expect(canStart(box("actor:User", { kind: "actor" }))).toBe(false);
    expect(canStart(undefined)).toBe(false);
  });

  it("is offered only on a use case's own view, at rest", () => {
    const at = { view: view(), inSystem: false, previewing: false, tried: false, busy: false, redrawing: false, leftover: false };
    expect(canStartOn(at)).toBe(true);
    expect(canStartOn({ ...at, view: null })).toBe(false);
    expect(canStartOn({ ...at, inSystem: true })).toBe(false);
    expect(canStartOn({ ...at, previewing: true })).toBe(false);
    expect(canStartOn({ ...at, tried: true })).toBe(false);
    // Another use case is being analyzed: what is on screen is no longer its analysis.
    expect(canStartOn({ ...at, busy: true })).toBe(false);
    // An update is being drawn: Rust already holds the new analysis, the canvas the old one.
    expect(canStartOn({ ...at, redrawing: true })).toBe(false);
    // A dropped try's or preview's diagram is still on screen: the analysis is the use case's, not what is shown.
    expect(canStartOn({ ...at, leftover: true })).toBe(false);
  });

  it("is each function an unknown call is handed, by its argument", () => {
    expect(startsOf(call([]))).toEqual([]);
    expect(startsOf(call([{ arg: 1, entry: "worker.ts#main", site: "worker.ts:digest" }]))).toEqual([
      { from: { kind: "call", site: "worker.ts:7", key: { module: "bullish", function: "process" }, arg: 1 }, label: "Start here" },
    ]);
    const two = startsOf(
      call([
        { arg: 0, entry: "worker.ts#main", site: "worker.ts:7" },
        { arg: 1, entry: "worker.ts#done", site: null },
      ]),
    );
    expect(two.map((s) => s.label)).toEqual(["Start from argument 1", "Start from argument 2"]);
    // A call with no key to name it offers nothing to start from.
    expect(startsOf({ ...call([{ arg: 1, entry: "worker.ts#main", site: "worker.ts:digest" }]), keys: [] })).toEqual([]);
  });
});

describe("starting one", () => {
  it("offers the view's actors and the usual starters, once each", () => {
    const v = view({
      boxes: [box("actor:Queue", { kind: "actor", label: "Queue" }), box("actor:OpenAI", { kind: "actor", label: "OpenAI" })],
    });
    expect(actorChoices(v)).toEqual(["Client", "Host", "OpenAI", "Queue", "Scheduler", "User"]);
  });

  it("asks for a title and a one-word actor", () => {
    expect(startProblem(" ", "Queue")).toBe("Give it a title.");
    expect(startProblem("digest", "")).toBe("Name who starts it, in one word: Queue, Client.");
    expect(startProblem("digest", "Job queue")).toBe("Name who starts it, in one word: Queue, Client.");
    expect(startProblem("digest", "Queue")).toBeNull();
  });
});

describe("a start in progress", () => {
  const from = { kind: "box", id: "worker.ts#main" } as const;
  const started = { from, useCase: "digest", draft: null, problem: null };

  it("shows while its use case is on screen", () => {
    expect(draftFor(started, "digest")).toBe(started);
  });

  it("goes when another use case or project takes the screen", () => {
    expect(draftFor(started, "mail")).toBeNull();
    expect(draftFor(started, "")).toBeNull();
    expect(draftFor(null, "digest")).toBeNull();
  });
});
