// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
  const edge: EdgeProps<LinkEdgeType> = {
    id: link.key,
    source: "a",
    target: "b",
    sourceX: 0,
    sourceY: 0,
    targetX: 100,
    targetY: 0,
    sourcePosition: Position.Right,
    targetPosition: Position.Left,
    data: { link, route: undefined, onPick: vi.fn<(id: number) => void>() },
  };

  /** The line drawn with this exchange selected in the app, or none. */
  function drawn(selectedExchange: number | null): HTMLElement {
    const { container } = render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange })}>
          <svg>
            <LinkEdge {...edge} />
          </svg>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    return container;
  }

  function cardOf(selectedExchange: number | null): Element {
    const card = drawn(selectedExchange).querySelector(".xcard");
    if (!card) throw new Error("no card drawn");
    return card;
  }

  it("stays at Overview when nothing on it is selected", () => {
    expect(cardOf(null).classList.contains("lvl-overview")).toBe(true);
  });

  it("shows Detail when an exchange on it is selected, however it was chosen", () => {
    expect(cardOf(1).classList.contains("lvl-detail")).toBe(true);
  });

  it("lets the count pill select the line's first exchange, as a button, and keeps the click from the line", async () => {
    const onPick = vi.fn<(id: number) => void>();
    const onLine = vi.fn<() => void>();
    render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: null })}>
          <svg onClick={onLine}>
            <LinkEdge {...edge} data={{ link, route: undefined, onPick }} />
          </svg>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    await userEvent.click(screen.getByRole("button", { name: "1 exchange, select" }));
    expect(onPick).toHaveBeenCalledExactlyOnceWith(1);
    expect(onLine).not.toHaveBeenCalled();
  });

  it("gives the focus to the first row once the pill's pick shows it", async () => {
    const onPick = vi.fn<(id: number) => void>();
    // In a div, not an svg: jsdom makes the card's buttons SVG elements there, which take no focus.
    const card = (selectedExchange: number | null): React.JSX.Element => (
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange })}>
          <div>
            <LinkEdge {...edge} data={{ link, route: undefined, onPick }} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>
    );
    const { container, rerender } = render(card(null));
    await userEvent.click(screen.getByRole("button", { name: "1 exchange, select" }));
    rerender(card(1));
    expect(document.activeElement).toBe(container.querySelector(".xrow-pick"));
  });

  it("gives the focus back to the pill when Escape lets the line go and hides the rows", async () => {
    const onPick = vi.fn<(id: number) => void>();
    const card = (selectedExchange: number | null): React.JSX.Element => (
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange })}>
          <div>
            <LinkEdge {...edge} data={{ link, route: undefined, onPick }} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>
    );
    const { container, rerender } = render(card(null));
    await userEvent.click(screen.getByRole("button", { name: "1 exchange, select" }));
    rerender(card(1));
    // Canvas lets go of the line on Escape in its card; the card is back at Overview.
    await userEvent.keyboard("{Escape}");
    rerender(card(null));
    expect(document.activeElement).toBe(container.querySelector(".xcount"));
  });

  it("gives the focus back to the pill when Escape ends the trace that showed an unselected card's rows", async () => {
    const traced = { datum: "x", path: { upstream: [], downstream: [] } };
    const card = (trace: typeof traced | null): React.JSX.Element => (
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: null, trace })}>
          <div>
            <LinkEdge {...edge} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>
    );
    const { container, rerender } = render(card(traced));
    expect(container.querySelector(".xcard")?.classList.contains("lvl-detail")).toBe(true);
    container.querySelector<HTMLButtonElement>(".xrow-pick")?.focus();
    // The app ends the trace on Escape; the card is back at Overview.
    await userEvent.keyboard("{Escape}");
    rerender(card(null));
    expect(document.activeElement).toBe(container.querySelector(".xcount"));
  });

  it("forgets an Escape that ended only one of selection and trace, so a later change keeps the focus where it is", async () => {
    const traced = { datum: "x", path: { upstream: [], downstream: [] } };
    const card = (selectedExchange: number | null, trace: typeof traced | null): React.JSX.Element => (
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange, trace })}>
          <div>
            <LinkEdge {...edge} />
            <button type="button">elsewhere</button>
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>
    );
    const { container, rerender } = render(card(1, traced));
    container.querySelector<HTMLButtonElement>(".xrow-pick")?.focus();
    await userEvent.keyboard("{Escape}");
    // Only the trace ended; the line is still selected and its rows still show.
    rerender(card(1, null));
    screen.getByRole("button", { name: "elsewhere" }).focus();
    rerender(card(null, null));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "elsewhere" }));
  });

  it("keeps Enter and Space on its buttons from the line, which would select its first exchange first", async () => {
    const onLineKey = vi.fn<() => void>();
    render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: null })}>
          <div onKeyDown={onLineKey}>
            <LinkEdge {...edge} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    screen.getByRole("button", { name: "1 exchange, select" }).focus();
    await userEvent.keyboard("{Enter}");
    await userEvent.keyboard(" ");
    expect(onLineKey).not.toHaveBeenCalled();
    await userEvent.keyboard("{Escape}");
    expect(onLineKey).toHaveBeenCalledOnce();
  });

  it("lets Enter from the card itself, not one of its buttons, reach the line", () => {
    const onLineKey = vi.fn<() => void>();
    const { container } = render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: null })}>
          <div onKeyDown={onLineKey}>
            <LinkEdge {...edge} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    const card = container.querySelector(".xcard");
    if (!card) throw new Error("no card drawn");
    fireEvent.keyDown(card, { key: "Enter" });
    expect(onLineKey).toHaveBeenCalledOnce();
  });

  it("leaves the focus alone when the line is selected some other way", () => {
    const { rerender } = render(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: null })}>
          <div>
            <LinkEdge {...edge} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    rerender(
      <ReactFlowProvider>
        <UiContext.Provider value={fakeUi({ selectedExchange: 1 })}>
          <div>
            <LinkEdge {...edge} />
          </div>
        </UiContext.Provider>
      </ReactFlowProvider>,
    );
    expect(document.activeElement).toBe(document.body);
  });

  it("draws the line selected with its card", () => {
    expect(drawn(1).querySelector("path.xedge")?.classList.contains("is-selected")).toBe(true);
  });
});
