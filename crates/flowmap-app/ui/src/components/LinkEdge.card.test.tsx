// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { Position, ReactFlowProvider, type EdgeProps } from "@xyflow/react";
import type * as Xyflow from "@xyflow/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { linkKey, type Link } from "../model/links";
import { exchange } from "../model/test-data";
import type { Level } from "../model/zoom";
import { UiContext } from "../ui";
import { LinkEdge, type LinkEdgeType } from "./LinkEdge";
import { fakeUi } from "./test-ui";

// At Overview, and the card drawn in place rather than in React Flow's label layer.
vi.mock("../hooks/useZoomLevel", () => ({ useZoomLevel: (): Level => "overview" }));
vi.mock("@xyflow/react", async (actual) => ({
  ...(await actual<typeof Xyflow>()),
  EdgeLabelRenderer: ({ children }: { children: ReactNode }): ReactNode => children,
}));

afterEach(cleanup);

describe("a line's card at Overview", () => {
  const link: Link = { key: linkKey("a", "b"), asker: "a", answerer: "b", exchanges: [exchange(1, "a", "b", { given: ["x"] })] };
  const edge = (selected: boolean): EdgeProps<LinkEdgeType> => ({
    id: link.key,
    source: "a",
    target: "b",
    sourceX: 0,
    sourceY: 0,
    targetX: 100,
    targetY: 0,
    sourcePosition: Position.Right,
    targetPosition: Position.Left,
    selected,
    data: { link, route: undefined, onPick: vi.fn<(id: number) => void>() },
  });

  function drawn(selected: boolean): HTMLElement {
    const { container } = render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi()}>
          <svg>
            <LinkEdge {...edge(selected)} />
          </svg>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    return container;
  }

  function cardOf(selected: boolean): Element {
    const card = drawn(selected).querySelector(".xcard");
    if (!card) throw new Error("no card drawn");
    return card;
  }

  it("stays at Overview when nothing on it is selected", () => {
    expect(cardOf(false).classList.contains("lvl-overview")).toBe(true);
  });

  it("shows Detail when the line is selected from the keyboard, which React Flow does without a click", () => {
    expect(cardOf(true).classList.contains("lvl-detail")).toBe(true);
  });

  it("draws the line selected too when React Flow selects it", () => {
    expect(drawn(true).querySelector("path.xedge")?.classList.contains("is-selected")).toBe(true);
  });
});
