// @vitest-environment jsdom
import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Selection } from "../../model/selection";
import { box, view } from "../../model/test-data";
import { renderInUi } from "../test-ui";
import { Inspector } from "./Inspector";

afterEach(cleanup);

const folder = box("src", { kind: "folder", label: "src", open: true, children: 1 });
const file = box("src/a.ts", { kind: "file", label: "a.ts", parent: "src", open: true, children: 1 });
const fn = box("src/a.ts#pay", { kind: "function", label: "pay", parent: "src/a.ts" });
const boxOf = new Map([folder, file, fn].map((b) => [b.id, b]));

describe("the Inspector's head for a box", () => {
  it("names the box on a band of its kind, after the boxes it is inside", () => {
    renderInUi(<Inspector view={view({ boxes: [folder, file, fn] })} sel={{ kind: "box", id: fn.id }} boxOf={boxOf} onSelect={() => {}} />);
    const head = screen.getByRole("banner");
    expect(head.classList.contains("pk-function")).toBe(true);
    expect(within(head).getByRole("heading", { level: 2 }).textContent).toBe("pay");
    const inside = within(head).getByRole("navigation", { name: "Inside" });
    expect(
      within(inside)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["src", "a.ts"]);
  });

  it("selects a container when its crumb is clicked", async () => {
    const onSelect = vi.fn<(s: Selection) => void>();
    renderInUi(<Inspector view={view({ boxes: [folder, file, fn] })} sel={{ kind: "box", id: fn.id }} boxOf={boxOf} onSelect={onSelect} />);
    await userEvent.click(screen.getByRole("button", { name: "a.ts" }));
    expect(onSelect).toHaveBeenCalledWith({ kind: "box", id: "src/a.ts" });
  });

  it("shows no crumbs for an outermost box", () => {
    renderInUi(<Inspector view={view({ boxes: [folder] })} sel={{ kind: "box", id: folder.id }} boxOf={boxOf} onSelect={() => {}} />);
    expect(screen.queryByRole("navigation")).toBeNull();
  });
});

describe("starting a use case from the Inspector", () => {
  it("is offered on a function's box, not a file's, and only where starting is possible", async () => {
    const onStart = vi.fn<(id: string) => void>();
    const v = view({ boxes: [folder, file, fn] });
    const { unmount } = renderInUi(
      <Inspector view={v} sel={{ kind: "box", id: fn.id }} boxOf={boxOf} onSelect={() => {}} onStart={onStart} />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Start a use case here" }));
    expect(onStart).toHaveBeenCalledWith("src/a.ts#pay");
    unmount();
    renderInUi(<Inspector view={v} sel={{ kind: "box", id: file.id }} boxOf={boxOf} onSelect={() => {}} onStart={onStart} />);
    expect(screen.queryByRole("button", { name: "Start a use case here" })).toBeNull();
    cleanup();
    renderInUi(<Inspector view={v} sel={{ kind: "box", id: fn.id }} boxOf={boxOf} onSelect={() => {}} />);
    expect(screen.queryByRole("button", { name: "Start a use case here" })).toBeNull();
  });
});

describe("pointing a broken use case at a function from the Inspector", () => {
  it("is offered on a function's box while one is being repaired", async () => {
    const point = vi.fn<(id: string) => void>();
    const v = view({ boxes: [folder, file, fn] });
    renderInUi(
      <Inspector view={v} sel={{ kind: "box", id: fn.id }} boxOf={boxOf} onSelect={() => {}} pointing={{ title: "Digest", point }} />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Point Digest here" }));
    expect(point).toHaveBeenCalledWith("src/a.ts#pay");
  });
});
