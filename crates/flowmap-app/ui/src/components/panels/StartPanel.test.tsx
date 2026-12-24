// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Draft } from "../../types";
import { StartPanel } from "./StartPanel";

afterEach(cleanup);

const draft: Draft = { entry: "worker.ts#main", site: "worker.ts:digest", title: "process digest", code: "async (job) => save(job)" };

describe("StartPanel", () => {
  it("says where the use case starts and names it after the function", () => {
    render(<StartPanel draft={draft} problem={null} actors={["Queue", "User"]} onStart={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByText("worker.ts#main")).toBeTruthy();
    expect(screen.getByText("worker.ts:digest")).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Title").value).toBe("process digest");
  });

  it("adds it once someone names who starts it, and says why when it cannot", async () => {
    const onStart = vi.fn(() => Promise.resolve("use-cases.toml: `x` is already a use case"));
    render(<StartPanel draft={draft} problem={null} actors={["Queue"]} onStart={onStart} onClose={vi.fn()} />);
    const add = screen.getByRole<HTMLButtonElement>("button", { name: "Add use case" });
    expect(add.disabled).toBe(true);
    expect(screen.getByText("Name who starts it, in one word: Queue, Client.")).toBeTruthy();
    await userEvent.type(screen.getByLabelText("Who starts it"), "Queue");
    await userEvent.click(add);
    expect(onStart).toHaveBeenCalledWith("process digest", "Queue");
    expect(screen.getByRole("alert").textContent).toContain("already a use case");
  });

  it("waits for the draft, or says why there is none", () => {
    const { rerender } = render(<StartPanel draft={null} problem={null} actors={[]} onStart={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByText("Reading…")).toBeTruthy();
    rerender(<StartPanel draft={null} problem="a use case starts at a function" actors={[]} onStart={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByRole("alert").textContent).toBe("a use case starts at a function");
  });
});
