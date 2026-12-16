// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CatalogList, CatalogRow, CatalogUse } from "../../types";
import { CatalogPanel } from "./CatalogPanel";

afterEach(cleanup);

const entry = (row: Partial<CatalogRow>, calls: number | null): CatalogUse => ({
  row: {
    kind: "exchange",
    index: 0,
    module: "openai",
    function: "OpenAI.*.*",
    teach: { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "OpenAI" },
    text: "",
    builtin: false,
    ...row,
  },
  calls,
  use_cases: calls,
});

const list: CatalogList = {
  complete: true,
  entries: [
    entry({}, 3),
    entry({ kind: "ignore", module: "clsx", function: "default", teach: { kind: "ignore", module: "clsx", function: "default" } }, 0),
    entry({ kind: "handler", index: 0, module: "fastify", function: "FastifyInstance.get", teach: null }, 1),
    entry({ builtin: true, kind: "sink", module: "node:http", function: "ServerResponse.end", teach: null }, 2),
  ],
};

function setup(l: CatalogList | null | undefined): Record<"onEdit" | "onRemove", ReturnType<typeof vi.fn>> {
  const onEdit = vi.fn();
  const onRemove = vi.fn((_r: CatalogRow) => Promise.resolve(null));
  render(<CatalogPanel list={l} onEdit={onEdit} onRemove={onRemove} onClose={() => {}} />);
  return { onEdit, onRemove };
}

describe("CatalogPanel", () => {
  it("lists the project's entries by package with their use, built-ins folded away", () => {
    setup(list);
    const ours = screen.getByRole("region", { name: "This project" });
    expect(
      within(ours)
        .getAllByRole("heading", { level: 4 })
        .map((h) => h.textContent),
    ).toEqual(["clsx", "fastify", "openai"]);
    expect(within(ours).getByText(/3 calls · 3 use cases/)).toBeTruthy();
    expect(within(ours).getByText(/Stale: no call in any use case/)).toBeTruthy();
    const builtin = screen.getByText(/Built in/).closest("details");
    expect(builtin?.open).toBe(false);
    expect(within(builtin as HTMLElement).queryByRole("button", { name: /Remove|Edit/ })).toBeNull();
  });

  it("filters to stale and to dismissed entries", async () => {
    setup(list);
    await userEvent.click(screen.getByRole("radio", { name: "Stale" }));
    expect(screen.queryByText("OpenAI.*.*")).toBeNull();
    expect(screen.getByText("default")).toBeTruthy();
    await userEvent.click(screen.getByRole("radio", { name: "Dismissed" }));
    expect(screen.getByText("default")).toBeTruthy();
    expect(screen.queryByText("FastifyInstance.get")).toBeNull();
  });

  it("edits only what Teach can make", async () => {
    const { onEdit } = setup(list);
    expect(screen.queryByRole("button", { name: "Edit fastify FastifyInstance.get" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Edit openai OpenAI.*.*" }));
    expect(onEdit).toHaveBeenCalledWith(list.entries[0]?.row);
  });

  it("removes an entry only once confirmed, and says why it could not", async () => {
    const { onRemove } = setup(list);
    await userEvent.click(screen.getByRole("button", { name: "Remove clsx default" }));
    expect(onRemove).not.toHaveBeenCalled();
    onRemove.mockResolvedValueOnce(".flowmap/catalog.toml changed on disk; look again");
    await userEvent.click(screen.getByRole("button", { name: "Confirm removing clsx default" }));
    expect(onRemove).toHaveBeenCalledWith(list.entries[1]?.row);
    expect(screen.getByRole("alert").textContent).toContain("changed on disk");
  });

  it("names each mutator by its methods, under Methods", async () => {
    const mutator = (index: number, methods: string): CatalogUse =>
      entry({ kind: "mutator", index, module: "", function: "", teach: null, text: `[[mutator]]\nmethods = [${methods}]` }, null);
    const { onRemove } = setup({ complete: true, entries: [mutator(0, '"push", "pop"'), mutator(1, '"draw"')] });
    const ours = screen.getByRole("region", { name: "This project" });
    expect(
      within(ours)
        .getAllByRole("heading", { level: 4 })
        .map((h) => h.textContent),
    ).toEqual(["Methods"]);
    expect(within(ours).getByText("mutator push, pop")).toBeTruthy();
    expect(within(ours).getByText("mutator draw")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Remove mutator draw" }));
    expect(screen.queryByRole("button", { name: "Confirm removing mutator push, pop" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Confirm removing mutator draw" }));
    expect(onRemove).toHaveBeenCalledWith(expect.objectContaining({ index: 1 }));
  });

  it("says when it is still counting, and when the use cases could not run", () => {
    setup(undefined);
    expect(screen.getByRole("status").textContent).toContain("Reading the catalog");
    cleanup();
    setup({ ...list, complete: false });
    expect(screen.getByText(/Some use cases did not run/)).toBeTruthy();
    cleanup();
    setup(null);
    expect(screen.getByText(/could not be read/)).toBeTruthy();
  });
});
