// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import { ReactFlowProvider, type NodeProps } from "@xyflow/react";
import { afterEach, describe, expect, it } from "vitest";
import type { BoxSince, Since } from "../model/since";
import { box } from "../model/test-data";
import type { VisibleBox } from "../types";
import { BoxView, type BoxNode } from "./BoxView";
import { fakeUi, renderInUi } from "./test-ui";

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
  commit: { id: "abc1234", short: "abc1234", title: "", author: "", time: 0n },
  boxes: new Map([[id, change]]),
  exchanges: new Map(),
  cmp: { boxes: [], exchanges: [], changed: [], inside: [] },
});

function renderBox(b: VisibleBox, since: Since | null = null): void {
  renderInUi(
    <ReactFlowProvider>
      <BoxView {...props(b)} />
    </ReactFlowProvider>,
    fakeUi({ since }),
  );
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
