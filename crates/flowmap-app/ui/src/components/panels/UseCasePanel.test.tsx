// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UseCasePanel } from "./UseCasePanel";

afterEach(cleanup);

const summary = { id: "digest", title: "Digest", entry: "jobs.ts#main", actor: "Queue" };

describe("UseCasePanel", () => {
  it("renames the use case to a new, non-blank title", async () => {
    const onRename = vi.fn(() => Promise.resolve(null));
    render(<UseCasePanel summary={summary} onRename={onRename} onRemove={vi.fn()} onClose={vi.fn()} />);
    const rename = screen.getByRole<HTMLButtonElement>("button", { name: "Rename" });
    expect(rename.disabled).toBe(true);
    const field = screen.getByLabelText("Title");
    await userEvent.clear(field);
    expect(rename.disabled).toBe(true);
    await userEvent.type(field, "Nightly digest");
    await userEvent.click(rename);
    expect(onRename).toHaveBeenCalledWith("Nightly digest");
  });

  it("removes it only once confirmed", async () => {
    const onRemove = vi.fn(() => Promise.resolve(null));
    render(<UseCasePanel summary={summary} onRename={vi.fn()} onRemove={onRemove} onClose={vi.fn()} />);
    await userEvent.click(screen.getByRole("button", { name: "Remove…" }));
    expect(onRemove).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove…" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove Digest" }));
    expect(onRemove).toHaveBeenCalledOnce();
  });

  it("says why a change was not made", async () => {
    const onRename = vi.fn(() => Promise.resolve("use-cases.toml: no use case `digest`; look again"));
    render(<UseCasePanel summary={summary} onRename={onRename} onRemove={vi.fn()} onClose={vi.fn()} />);
    await userEvent.type(screen.getByLabelText("Title"), "!");
    await userEvent.click(screen.getByRole("button", { name: "Rename" }));
    expect(screen.getByRole("alert").textContent).toContain("look again");
  });
});
