// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";
import type { Hit } from "../types";
import { SearchBox } from "./SearchBox";

afterEach(cleanup);

const hit = (box: string, label = box): Hit => ({ kind: "box", box, label, detail: "", datum: null });

function setup(find: (q: string) => Promise<Hit[]>): { onJump: Mock<(h: Hit) => void>; input: HTMLElement } {
  const onJump = vi.fn<(h: Hit) => void>();
  render(<SearchBox find={find} kindOf={() => "function"} onJump={onJump} />);
  return { onJump, input: screen.getByRole("combobox", { name: "Find a function or datum" }) };
}

describe("SearchBox", () => {
  it("asks once typing pauses, and lists the hits", async () => {
    const find = vi.fn((q: string) => Promise.resolve([hit(`${q}-1`), hit(`${q}-2`)]));
    const { input } = setup(find);
    await userEvent.type(input, "pay");
    expect(await screen.findAllByRole("option")).toHaveLength(2);
    expect(find).toHaveBeenLastCalledWith("pay");
    expect(input).toHaveProperty("ariaExpanded", "true");
  });

  it("jumps to the active hit with Enter, and Down moves it", async () => {
    const { input, onJump } = setup(() => Promise.resolve([hit("a"), hit("b")]));
    await userEvent.type(input, "x");
    await screen.findAllByRole("option");
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onJump).toHaveBeenCalledWith(hit("b"));
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("tells assistive tech that it suggests from a list, and which hit is active", async () => {
    const { input } = setup(() => Promise.resolve([hit("a"), hit("b")]));
    expect(input.getAttribute("aria-autocomplete")).toBe("list");
    await userEvent.type(input, "x");
    await screen.findAllByRole("option");
    await userEvent.keyboard("{ArrowDown}");
    expect(input.getAttribute("aria-activedescendant")).toBe(screen.getByRole("option", { selected: true }).id);
  });

  it("says so when nothing matches", async () => {
    const { input } = setup(() => Promise.resolve([]));
    await userEvent.type(input, "zzz");
    expect(await screen.findByText("Nothing in this use case is called that")).toBeTruthy();
  });

  it("drops an older answer that arrives after a newer one", async () => {
    const answers = new Map<string, (h: Hit[]) => void>();
    const find = (q: string): Promise<Hit[]> => new Promise((resolve) => answers.set(q, resolve));
    const { input } = setup(find);
    await userEvent.type(input, "a");
    await waitFor(() => {
      expect(answers.has("a")).toBe(true);
    });
    await userEvent.type(input, "b");
    await waitFor(() => {
      expect(answers.has("ab")).toBe(true);
    });
    answers.get("ab")?.([hit("new")]);
    expect(await screen.findByText("new")).toBeTruthy();
    answers.get("a")?.([hit("old")]);
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText("old")).toBeNull();
  });

  it("clears with Escape", async () => {
    const { input } = setup(() => Promise.resolve([hit("a")]));
    await userEvent.type(input, "a");
    await screen.findAllByRole("option");
    await userEvent.keyboard("{Escape}");
    expect(input).toHaveProperty("value", "");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("takes the focus on Ctrl+K and Cmd+K", async () => {
    const { input } = setup(() => Promise.resolve([]));
    await userEvent.keyboard("{Control>}k{/Control}");
    expect(document.activeElement).toBe(input);
    input.blur();
    await userEvent.keyboard("{Meta>}k{/Meta}");
    expect(document.activeElement).toBe(input);
  });

  it("takes the focus on / outside a text field, and on Ctrl+F", async () => {
    const { input } = setup(() => Promise.resolve([]));
    await userEvent.keyboard("/");
    expect(document.activeElement).toBe(input);
    input.blur();
    await userEvent.keyboard("{Control>}f{/Control}");
    expect(document.activeElement).toBe(input);
  });

  it("says it is done when left empty, but not when the field is back in use before the pause ends", () => {
    vi.useFakeTimers();
    try {
      const onDone = vi.fn<() => void>();
      render(<SearchBox find={() => Promise.resolve([])} kindOf={() => "function"} onJump={() => {}} onDone={onDone} />);
      const input = screen.getByRole("combobox", { name: "Find a function or datum" });
      input.focus();
      fireEvent.blur(input);
      input.focus();
      fireEvent.change(input, { target: { value: "pa" } });
      vi.advanceTimersByTime(200);
      expect(onDone).not.toHaveBeenCalled();
      fireEvent.change(input, { target: { value: "" } });
      input.blur();
      vi.advanceTimersByTime(200);
      expect(onDone).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
    }
  });

  it("says nothing once it is gone, when it was closed in the pause after leaving it", () => {
    vi.useFakeTimers();
    try {
      const onDone = vi.fn<() => void>();
      const { unmount } = render(
        <SearchBox find={() => Promise.resolve([])} kindOf={() => "function"} onJump={() => {}} onDone={onDone} />,
      );
      const input = screen.getByRole("combobox", { name: "Find a function or datum" });
      input.focus();
      input.blur();
      unmount();
      vi.advanceTimersByTime(200);
      expect(onDone).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});
