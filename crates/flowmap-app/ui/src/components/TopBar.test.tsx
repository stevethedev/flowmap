// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";
import { commit } from "../model/test-data";
import type { Opened } from "../types";
import { SYSTEM_CASE, TopBar } from "./TopBar";

type Props = Parameters<typeof TopBar>[0];

afterEach(cleanup);

const project: Opened = {
  name: "shop",
  cases: [
    { id: "pay", title: "Pay", entry: "a.ts#pay", actor: "User" },
    { id: "refund", title: "Refund", entry: "a.ts#refund", actor: "User" },
  ],
  problem: null,
  last_case: null,
};

function renderBar(over: Partial<Props> = {}): void {
  render(
    <TopBar
      project={project}
      useCase="pay"
      busy={false}
      onPickCase={() => {}}
      search={null}
      mode={null}
      onMode={() => {}}
      comparing={null}
      diagnostics={null}
      onDiagnostics={() => {}}
      sideShown
      onSide={() => {}}
      canExport
      onExport={() => {}}
      onFindUseCases={() => {}}
      onOpenFolder={() => {}}
      {...over}
    />,
  );
}

function setup(): { onPickCase: Mock<(id: string) => void>; picker: HTMLSelectElement } {
  const onPickCase = vi.fn<(id: string) => void>();
  renderBar({ onPickCase });
  const picker = screen.getByRole("combobox", { name: "Use case" });
  if (!(picker instanceof HTMLSelectElement)) throw new Error("the use-case picker is not a select");
  return { onPickCase, picker };
}

describe("TopBar's use-case picker", () => {
  it("runs a use case picked with the pointer at once", async () => {
    const { onPickCase, picker } = setup();
    await userEvent.selectOptions(picker, "refund");
    expect(onPickCase).toHaveBeenCalledExactlyOnceWith("refund");
  });

  it("waits while the arrows move through the use cases, and runs the one chosen with Enter", () => {
    const { onPickCase, picker } = setup();
    fireEvent.keyDown(picker, { key: "ArrowDown" });
    fireEvent.change(picker, { target: { value: "refund" } });
    fireEvent.keyDown(picker, { key: "ArrowUp" });
    fireEvent.change(picker, { target: { value: SYSTEM_CASE } });
    expect(onPickCase).not.toHaveBeenCalled();
    expect(picker.value).toBe(SYSTEM_CASE);
    fireEvent.keyDown(picker, { key: "Enter" });
    expect(onPickCase).toHaveBeenCalledExactlyOnceWith(SYSTEM_CASE);
  });

  it("runs the one the arrows stopped on when the picker loses the focus", () => {
    const { onPickCase, picker } = setup();
    fireEvent.keyDown(picker, { key: "ArrowDown" });
    fireEvent.change(picker, { target: { value: "refund" } });
    fireEvent.blur(picker);
    expect(onPickCase).toHaveBeenCalledExactlyOnceWith("refund");
  });

  it("runs the one the arrows stopped on once they rest", () => {
    vi.useFakeTimers();
    try {
      const { onPickCase, picker } = setup();
      fireEvent.keyDown(picker, { key: "ArrowDown" });
      fireEvent.change(picker, { target: { value: "refund" } });
      vi.advanceTimersByTime(500);
      expect(onPickCase).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1000);
      expect(onPickCase).toHaveBeenCalledExactlyOnceWith("refund");
    } finally {
      vi.useRealTimers();
    }
  });

  it("runs nothing when the arrows come back to the use case on screen", () => {
    const { onPickCase, picker } = setup();
    fireEvent.keyDown(picker, { key: "ArrowDown" });
    fireEvent.change(picker, { target: { value: "refund" } });
    fireEvent.keyDown(picker, { key: "ArrowUp" });
    fireEvent.change(picker, { target: { value: "pay" } });
    fireEvent.blur(picker);
    expect(onPickCase).not.toHaveBeenCalled();
  });

  it("offers the system view when there are several use cases, and Export as a menu button", () => {
    setup();
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["System: all use cases", "Pay", "Refund"]);
    expect(screen.getByRole("button", { name: "Export" }).getAttribute("aria-haspopup")).toBe("menu");
  });

  it("names the project on the picker too, since a narrow window shows only the picker", () => {
    const { picker } = setup();
    expect(picker.title).toBe("shop");
    expect(screen.getByRole("heading", { name: "Flowmap" })).toBeTruthy();
  });
});

describe("TopBar's other controls", () => {
  it("opens a folder or finds use cases from the More menu", async () => {
    const onOpenFolder = vi.fn<() => void>();
    const onFindUseCases = vi.fn<() => void>();
    renderBar({ onOpenFolder, onFindUseCases });
    const more = screen.getByRole("button", { name: "More" });
    expect(more.getAttribute("aria-haspopup")).toBe("menu");
    await userEvent.click(more);
    const menu = screen.getByRole("menu", { name: "More" });
    expect(
      within(menu)
        .getAllByRole("menuitem")
        .map((i) => i.textContent),
    ).toEqual(["Open folder…", "Find use cases"]);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onFindUseCases).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(more);
    await userEvent.click(more);
    await userEvent.click(screen.getByRole("menuitem", { name: "Open folder…" }));
    expect(onOpenFolder).toHaveBeenCalledOnce();
  });

  it("offers only Open folder in the More menu with no folder open", async () => {
    renderBar({ project: null, canExport: false });
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Open folder…"]);
    expect(screen.queryByRole("button", { name: "Export" })).toBeNull();
  });

  it("checks for updates from the More menu, and turns the automatic checks off and on", async () => {
    const onCheck = vi.fn<() => void>();
    const onAutoCheck = vi.fn<(on: boolean) => void>();
    renderBar({ updates: { version: "0.1.0", autoCheck: true, onCheck, onAutoCheck } });
    const more = screen.getByRole("button", { name: "More" });
    await userEvent.click(more);
    await userEvent.click(screen.getByRole("menuitem", { name: "Check for updates (you have 0.1.0)" }));
    expect(onCheck).toHaveBeenCalledOnce();
    await userEvent.click(more);
    await userEvent.click(screen.getByRole("menuitem", { name: "Stop checking for updates by itself" }));
    expect(onAutoCheck).toHaveBeenCalledWith(false);
    cleanup();
    renderBar({ updates: { version: "0.1.0", autoCheck: false, onCheck, onAutoCheck } });
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Check for updates by itself" }));
    expect(onAutoCheck).toHaveBeenLastCalledWith(true);
  });

  it("names the Diagnostics button with the view's gaps, and says whether the panel is shown", async () => {
    const onDiagnostics = vi.fn<() => void>();
    renderBar({ diagnostics: { shown: true, gaps: 3 }, onDiagnostics });
    const button = screen.getByRole("button", { name: "Diagnostics, 3 gaps" });
    expect(button.getAttribute("aria-pressed")).toBe("true");
    await userEvent.click(button);
    expect(onDiagnostics).toHaveBeenCalledOnce();
  });

  it("names the Diagnostics button plainly with no gaps, and has none without diagnostics", () => {
    renderBar({ diagnostics: { shown: false, gaps: 0 } });
    expect(screen.getByRole("button", { name: "Diagnostics" }).getAttribute("aria-pressed")).toBe("false");
    cleanup();
    renderBar();
    expect(screen.queryByRole("button", { name: /Diagnostics/ })).toBeNull();
  });

  it("switches between Diagram and Outline", async () => {
    const onMode = vi.fn<(m: "diagram" | "outline") => void>();
    renderBar({ mode: "diagram", onMode });
    const group = screen.getByRole("group", { name: "Show as" });
    expect(within(group).getByRole("button", { name: "Diagram" }).getAttribute("aria-pressed")).toBe("true");
    await userEvent.click(within(group).getByRole("button", { name: "Outline" }));
    expect(onMode).toHaveBeenCalledWith("outline");
  });

  it("picks a commit to compare with", async () => {
    const setSinceId = vi.fn<(id: string) => void>();
    const commits = [commit("aaaaaaaa1", "now"), commit("bbbbbbbb2", "before")];
    renderBar({ comparing: { commits, sinceId: "", setSinceId, since: null } });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Compare with" }), "bbbbbbbb2");
    expect(setSinceId).toHaveBeenCalledWith("bbbbbbbb2");
  });

  it("shows and hides the side panel", async () => {
    const onSide = vi.fn<() => void>();
    renderBar({ sideShown: false, onSide });
    const toggle = screen.getByRole("button", { name: "Side panel" });
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    await userEvent.click(toggle);
    expect(onSide).toHaveBeenCalledOnce();
  });
});
