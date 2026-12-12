// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { exchange } from "../model/test-data";
import { Row } from "./LinkEdge";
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
