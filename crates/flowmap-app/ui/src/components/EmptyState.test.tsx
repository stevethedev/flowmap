// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EmptyState } from "./EmptyState";

afterEach(cleanup);

describe("EmptyState", () => {
  it("offers to open a folder when none is open", async () => {
    const onOpenFolder = vi.fn<() => void>();
    render(<EmptyState opened={false} problem={null} busy={false} onFindUseCases={() => {}} onOpenFolder={onOpenFolder} />);
    await userEvent.click(screen.getByRole("button", { name: "Open folder…" }));
    expect(onOpenFolder).toHaveBeenCalledOnce();
  });

  it("offers to find use cases in a folder with none", async () => {
    const onFindUseCases = vi.fn<() => void>();
    render(<EmptyState opened problem="No .flowmap/use-cases.toml" busy={false} onFindUseCases={onFindUseCases} onOpenFolder={() => {}} />);
    expect(screen.queryByRole("button", { name: "Open folder…" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Find use cases in the code" }));
    expect(onFindUseCases).toHaveBeenCalledOnce();
  });
});
