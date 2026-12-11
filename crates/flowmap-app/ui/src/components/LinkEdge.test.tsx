// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { exchange } from "../model/test-data";
import { Row } from "./LinkEdge";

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
    render(
      <div onClick={onLine}>
        <Row {...props} />
      </div>,
    );
    await userEvent.click(screen.getByRole("button"));
    expect(props.onPick).toHaveBeenCalledExactlyOnceWith(7);
    expect(onLine).not.toHaveBeenCalled();
  });

  it("reads as the exchange, its condition, and whether it is selected", () => {
    render(<Row {...rowFor({ selected: true })} />);
    const row = screen.getByRole("button");
    expect(row.textContent).toBe("Exchange {true}For ∅when first");
    expect(row.getAttribute("aria-pressed")).toBe("true");
  });
});
