// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { escapeLetsGoOfLine, shownTrace, type Trace } from "./selection";

type Places = Record<"line" | "card" | "row" | "box" | "field", Element | null>;

/** A canvas as React Flow draws it: a line, its card in the label layer, a box, and a field elsewhere. */
function canvas(): Places {
  document.body.innerHTML = `
    <div class="react-flow">
      <svg><g class="react-flow__edge" tabindex="0"><path class="xedge"></path></g></svg>
      <div class="react-flow__edgelabel-renderer"><div class="xcard"><button class="xrow-pick">row</button></div></div>
      <div class="react-flow__node"><div class="box" tabindex="0">box</div></div>
    </div>
    <input class="search" />`;
  const at = (selector: string): Element | null => document.querySelector(selector);
  return { line: at(".react-flow__edge"), card: at(".xcard"), row: at(".xrow-pick"), box: at(".box"), field: at(".search") };
}

describe("Escape and the selected line", () => {
  it("lets go of the line when Escape is pressed on it or in its card", () => {
    const { line, card, row } = canvas();
    expect(escapeLetsGoOfLine("Escape", line)).toBe(true);
    expect(escapeLetsGoOfLine("Escape", card)).toBe(true);
    expect(escapeLetsGoOfLine("Escape", row)).toBe(true);
  });

  it("keeps the selection for Escape anywhere else, and for other keys", () => {
    const { line, box, field } = canvas();
    expect(escapeLetsGoOfLine("Escape", box)).toBe(false);
    expect(escapeLetsGoOfLine("Escape", field)).toBe(false);
    expect(escapeLetsGoOfLine("Escape", null)).toBe(false);
    expect(escapeLetsGoOfLine("Enter", line)).toBe(false);
  });
});

describe("the trace on screen", () => {
  const trace: Trace = { datum: "a", path: { upstream: [], downstream: ["b"] } };

  it("is the trace while the analysis is shown", () => {
    expect(shownTrace(trace, false)).toBe(trace);
  });

  it("is suspended while a preview covers the analysis", () => {
    expect(shownTrace(trace, true)).toBeNull();
    expect(shownTrace(null, true)).toBeNull();
  });
});
