// @vitest-environment jsdom
import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Selection } from "../../model/selection";
import { box, view } from "../../model/test-data";
import { renderInUi } from "../test-ui";
import { Inspector, type GroupActions } from "./Inspector";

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

describe("groups from the Inspector", () => {
  const sys = box(".", { kind: "system", label: "flowmap", open: true, children: 2 });
  const core = box("core/", { kind: "folder", label: "core/", parent: ".", children: 1 });
  const cli = box("cli/", { kind: "folder", label: "cli/", parent: ".", children: 1 });
  const group = box("group:.|front", { kind: "group", label: "Front", parent: ".", children: 1, note: "What people run" });
  const all = [sys, core, cli, group];
  const byId = new Map(all.map((b) => [b.id, b]));
  const actions = (picked: readonly string[] = []): GroupActions => ({
    picked,
    onGroup: vi.fn<GroupActions["onGroup"]>(),
    onRemove: vi.fn<GroupActions["onRemove"]>(() => Promise.resolve(null)),
    onClearPicked: vi.fn<GroupActions["onClearPicked"]>(),
  });
  const show = (id: string, groups?: GroupActions): void => {
    renderInUi(<Inspector view={view({ boxes: all })} sel={{ kind: "box", id }} boxOf={byId} onSelect={() => {}} groups={groups} />);
  };

  it("groups a folder with its siblings, and offers nothing where groups cannot be made", async () => {
    const g = actions();
    show("core/", g);
    await userEvent.click(screen.getByRole("button", { name: "Group with siblings…" }));
    expect(g.onGroup).toHaveBeenCalledWith(".", null, ["core/"]);
    cleanup();
    show("core/");
    expect(screen.queryByRole("button", { name: "Group with siblings…" })).toBeNull();
    cleanup();
    show(".", actions());
    expect(screen.queryByRole("button", { name: "Group with siblings…" })).toBeNull();
  });

  it("offers the boxes picked on the canvas, whatever is selected", async () => {
    const g = actions(["core/", "cli/"]);
    show(".", g);
    const picked = screen.getByRole("region", { name: "Picked boxes" });
    expect(within(picked).getByText("2 boxes picked: core/, cli/")).toBeTruthy();
    await userEvent.click(within(picked).getByRole("button", { name: "Group these 2…" }));
    expect(g.onGroup).toHaveBeenCalledWith(".", null, ["core/", "cli/"]);
    await userEvent.click(within(picked).getByRole("button", { name: "Clear" }));
    expect(g.onClearPicked).toHaveBeenCalled();
  });

  it("edits a group, and removes it only once asked again", async () => {
    const g = actions();
    show(group.id, g);
    await userEvent.click(screen.getByRole("button", { name: "Edit group…" }));
    expect(g.onGroup).toHaveBeenCalledWith(".", "group:.|front", []);
    await userEvent.click(screen.getByRole("button", { name: "Remove group" }));
    expect(g.onRemove).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove group" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(g.onRemove).toHaveBeenCalledWith("group:.|front");
  });
});
