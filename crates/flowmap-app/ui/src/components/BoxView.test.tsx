// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import { ReactFlowProvider, type NodeProps } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BoxSince, Since } from "../model/since";
import type { Level } from "../model/zoom";
import { box } from "../model/test-data";
import type { VisibleBox } from "../types";
import { BoxView, type BoxNode } from "./BoxView";
import type { Ui } from "../ui";
import { fakeUi, renderInUi } from "./test-ui";

// Zoomed out to Overview, where only selected and traced boxes show their Detail.
vi.mock("../hooks/useZoomLevel", () => ({ useZoomLevel: (): Level => "overview" }));

afterEach(cleanup);

const props = (b: VisibleBox): NodeProps<BoxNode> => ({
  id: b.id,
  type: "box",
  data: { box: b },
  selected: false,
  dragging: false,
  draggable: false,
  selectable: true,
  deletable: false,
  isConnectable: false,
  zIndex: 0,
  positionAbsoluteX: 0,
  positionAbsoluteY: 0,
});

const sinceFor = (id: string, change: BoxSince): Since => ({
  commit: { short: "abc1234", title: "" },
  boxes: new Map([[id, change]]),
  exchanges: new Map(),
  cmp: { boxes: [], exchanges: [], changed: [], inside: [] },
});

function renderBox(b: VisibleBox, since: Since | null = null, over: Partial<Ui> = {}): HTMLElement {
  const { container } = renderInUi(
    <ReactFlowProvider>
      <BoxView {...props(b)} />
    </ReactFlowProvider>,
    fakeUi({ since, ...over }),
  );
  const el = container.querySelector(".box");
  if (!(el instanceof HTMLElement)) throw new Error("no box drawn");
  return el;
}

describe("a box against an earlier commit", () => {
  it("marks a closed box changed inside with the amber badge", () => {
    renderBox(box("f"), sinceFor("f", "inside"));
    const badge = screen.getByText("changed inside");
    expect(badge.classList.contains("inside")).toBe(true);
  });

  it("leaves a new box's badge green", () => {
    renderBox(box("f"), sinceFor("f", "added"));
    expect(screen.getByText("new").classList.contains("inside")).toBe(false);
  });
});

describe("a box while a datum is traced", () => {
  const trace = { datum: "draft", path: { upstream: [], downstream: ["saved"] } };

  it("shows Detail and is not faded when the datum only passes along its lines", () => {
    // identity/rename: onSave hands `draft` on without annotating it.
    const el = renderBox(box("app.ts#onSave", { kind: "function" }), null, { trace, linesOf: new Map([["app.ts#onSave", ["draft"]]]) });
    expect(el.classList.contains("lvl-detail")).toBe(true);
    expect(el.classList.contains("is-faded")).toBe(false);
  });

  it("stays at Overview, faded, when nothing it touches is on the path", () => {
    const el = renderBox(box("app.ts#other", { kind: "function" }), null, { trace, linesOf: new Map([["app.ts#other", ["x"]]]) });
    expect(el.classList.contains("lvl-overview")).toBe(true);
    expect(el.classList.contains("is-faded")).toBe(true);
  });
});

describe("a closed box's gap corner at Overview", () => {
  it("says how many gaps it marks, since its gap lines are hidden", () => {
    const el = renderBox(box("f"), null, { gapsOf: new Map([["f", ["x is never made", "y is never made"]]]) });
    const mark = el.querySelector(".gap-mark");
    expect(mark?.getAttribute("aria-hidden")).toBeNull();
    expect(mark?.textContent).toBe("2 gaps");
  });

  it("names a single gap in the singular", () => {
    const el = renderBox(box("f"), null, { gapsOf: new Map([["f", ["x is never made"]]]) });
    expect(el.querySelector(".gap-mark")?.textContent).toBe("1 gap");
  });
});

describe("a box that makes calls Flowmap cannot see into", () => {
  it("carries a mark saying how many, in the head beside its name", () => {
    const el = renderBox(box("f"), null, { unknownOf: new Map([["f", 2]]) });
    const mark = el.querySelector(".unknown-mark");
    expect(mark?.getAttribute("title")).toBe("2 calls Flowmap cannot see into: Diagnostics lists them to teach");
    expect(mark?.textContent).toContain("2 calls Flowmap cannot see into");
  });

  it("has none when it makes none", () => {
    expect(renderBox(box("f")).querySelector(".unknown-mark")).toBeNull();
  });
});
