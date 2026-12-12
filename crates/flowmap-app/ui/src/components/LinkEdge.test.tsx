// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ReactFlowProvider, Position, type EdgeProps } from "@xyflow/react";
import { FocusContext } from "../hooks/useHoverFocus";
import { linkKey, type Link } from "../model/links";
import { exchange } from "../model/test-data";
import { LinkEdge, Row, type LinkEdgeType } from "./LinkEdge";
import { fakeUi, renderInUi } from "./test-ui";

afterEach(cleanup);

const rowFor = (over: Partial<Parameters<typeof Row>[0]> = {}): Parameters<typeof Row>[0] => ({
  x: exchange(7, "a", "b", { given: ["true"], when: "first" }),
  mark: "plain",
  since: undefined,
  changed: false,
  selected: false,
  commit: undefined,
  onPick: vi.fn<(id: number) => void>(),
  ...over,
});

describe("a card's row", () => {
  it("picks its own exchange, and the click stops at the row", async () => {
    // The line under the card selects its first exchange when clicked; a row's click must not reach it.
    const onLine = vi.fn<() => void>();
    const props = rowFor();
    renderInUi(
      <div onClick={onLine}>
        <Row {...props} />
      </div>,
    );
    await userEvent.click(screen.getByRole("button", { name: "Exchange {true} For ∅ when first" }));
    expect(props.onPick).toHaveBeenCalledExactlyOnceWith(7);
    expect(onLine).not.toHaveBeenCalled();
  });

  it("traces a datum clicked in it, without picking the exchange", async () => {
    const ui = fakeUi();
    const onLine = vi.fn<() => void>();
    const props = rowFor();
    renderInUi(
      <div onClick={onLine}>
        <Row {...props} />
      </div>,
      ui,
    );
    await userEvent.click(screen.getByRole("button", { name: "true" }));
    expect(ui.pickDatum).toHaveBeenCalledExactlyOnceWith("true");
    expect(props.onPick).not.toHaveBeenCalled();
    expect(onLine).not.toHaveBeenCalled();
  });

  it("selects its exchange from a datum where nothing can be traced, as in the system view", async () => {
    const ui = fakeUi({ canTrace: false });
    const onLine = vi.fn<() => void>();
    const props = rowFor();
    renderInUi(
      <div onClick={onLine}>
        <Row {...props} />
      </div>,
      ui,
    );
    await userEvent.click(screen.getByRole("button", { name: "true" }));
    expect(ui.pickDatum).not.toHaveBeenCalled();
    expect(props.onPick).toHaveBeenCalledExactlyOnceWith(7);
    expect(onLine).not.toHaveBeenCalled();
  });

  it("reads as the exchange, its condition, and whether it is selected", () => {
    const { container } = renderInUi(<Row {...rowFor({ selected: true })} />);
    expect(container.textContent).toBe("Exchange {true}For ∅when first");
    const pick = screen.getByRole("button", { name: "Exchange {true} For ∅ when first" });
    expect(pick.getAttribute("aria-pressed")).toBe("true");
  });

  it("selects its exchange from +N rather than growing past the size ELK gave the card", async () => {
    // The card is sized for three chips a set; the inspector lists the whole set.
    const props = rowFor({ x: exchange(9, "a", "b", { given: ["a", "b", "c", "d", "e"] }) });
    renderInUi(<Row {...props} />);
    await userEvent.click(screen.getByRole("button", { name: "Select this exchange to see all 5" }));
    expect(props.onPick).toHaveBeenCalledExactlyOnceWith(9);
    expect(screen.queryByRole("button", { name: "d" })).toBeNull();
  });

  it("marks a conditional row, and only that", () => {
    const { container } = renderInUi(
      <>
        <Row {...rowFor()} />
        <Row {...rowFor({ x: exchange(8, "a", "b", { given: ["x"] }) })} />
      </>,
    );
    const rows = [...container.querySelectorAll(".xrow")];
    expect(rows.map((r) => r.classList.contains("is-cond"))).toEqual([true, false]);
  });
});

describe("a line", () => {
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

  function lineOf(over: Parameters<typeof fakeUi>[0]): Element {
    const { container } = renderInUi(
      <ReactFlowProvider>
        <FocusContext.Provider value={{ boxes: new Set(["a", "b"]), links: new Set([link.key]) }}>
          <svg>
            <LinkEdge {...edge} />
          </svg>
        </FocusContext.Provider>
      </ReactFlowProvider>,
      fakeUi(over),
    );
    const path = container.querySelector("path.xedge");
    if (!path) throw new Error("no line drawn");
    return path;
  }

  it("draws ink, like its arrowhead, when a hovered box lights it", () => {
    const line = lineOf({});
    expect(line.classList.contains("is-hot")).toBe(true);
    expect(line.getAttribute("marker-end")).toBe("url(#fm-arrow-ink)");
  });

  it("stays blue, like its arrowhead, when it is selected as well", () => {
    const line = lineOf({ selectedExchange: 1 });
    expect(line.classList.contains("is-hot")).toBe(false);
    expect(line.getAttribute("marker-end")).toBe("url(#fm-arrow-select)");
  });
});
