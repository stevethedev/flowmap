// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";
import type { Selection } from "../model/selection";
import { box, exchange, view } from "../model/test-data";
import { Outline } from "./Outline";

afterEach(cleanup);

const boxes = [
  box("a.ts", { kind: "file", label: "a.ts", children: 1 }),
  box("b.ts", { kind: "file", label: "b.ts", open: true, children: 1 }),
  box("b.ts#f", { label: "f", parent: "b.ts" }),
];
const v = view({ boxes, exchanges: [exchange(1, "b.ts#f", "a.ts", { given: ["id"], got: ["user"] })] });

interface Setup {
  onSelect: Mock<(s: Selection) => void>;
  onToggle: Mock<(id: string, opening: boolean) => void>;
  items: HTMLElement[];
}

function setup(sel: Selection = null): Setup {
  const onSelect = vi.fn<(s: Selection) => void>();
  const onToggle = vi.fn<(id: string, opening: boolean) => void>();
  render(<Outline view={v} sel={sel} boxOf={new Map(boxes.map((b) => [b.id, b]))} onSelect={onSelect} onToggle={onToggle} />);
  return { onSelect, onToggle, items: screen.getAllByRole("treeitem") };
}

describe("Outline", () => {
  it("is a tree of boxes and the exchanges they ask, one stop in the tab order", () => {
    const { items } = setup();
    expect(screen.getByRole("tree", { name: "Diagram outline" })).toBeTruthy();
    expect(items.map((i) => i.textContent)).toEqual(["▸a.ts file", "▾b.ts file", "·f function", "Exchange {id} For {user} with a.ts"]);
    expect(items.map((i) => i.getAttribute("aria-level"))).toEqual(["1", "1", "2", "3"]);
    expect(items.map((i) => i.tabIndex)).toEqual([0, -1, -1, -1]);
    expect(items[0].getAttribute("aria-expanded")).toBe("false");
    expect(items[1].getAttribute("aria-expanded")).toBe("true");
  });

  it("moves the focus with the arrows", async () => {
    const { items } = setup();
    items[0].focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(items[1]);
    await userEvent.keyboard("{End}");
    expect(document.activeElement).toBe(items[3]);
    await userEvent.keyboard("{ArrowLeft}");
    expect(document.activeElement).toBe(items[2]);
  });

  it("opens and closes with Right and Left, and selects with Enter", async () => {
    const { items, onToggle, onSelect } = setup();
    items[0].focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(onToggle).toHaveBeenCalledWith("a.ts", true);
    await userEvent.keyboard("{ArrowDown}{ArrowLeft}");
    expect(onToggle).toHaveBeenCalledWith("b.ts", false);
    await userEvent.keyboard("{End}{Enter}");
    expect(onSelect).toHaveBeenCalledWith({ kind: "exchange", id: 1 });
  });

  it("marks the selected row", () => {
    const { items } = setup({ kind: "box", id: "b.ts" });
    expect(items.map((i) => i.getAttribute("aria-selected"))).toEqual(["false", "true", "false", "false"]);
  });
});
