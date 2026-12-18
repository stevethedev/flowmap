// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { NARROW } from "../hooks/useNarrow";
import { commit } from "../model/test-data";
import type { BoxKind, Hit, Opened } from "../types";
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
      onCatalog={() => {}}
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

describe("TopBar's use-case options", () => {
  it("opens the use case's rename and remove, but not for the system view", async () => {
    const onUseCase = vi.fn<() => void>();
    renderBar({ onUseCase });
    await userEvent.click(screen.getByRole("button", { name: "Rename or remove this use case" }));
    expect(onUseCase).toHaveBeenCalledOnce();
    cleanup();
    renderBar({ onUseCase, useCase: SYSTEM_CASE });
    expect(screen.queryByRole("button", { name: "Rename or remove this use case" })).toBeNull();
  });
});

describe("TopBar's use-case health", () => {
  it("marks broken use cases in the picker and says how many need attention", async () => {
    const onOpen = vi.fn<() => void>();
    renderBar({ health: { broken: new Set(["refund"]), label: "1 use case needs attention", onOpen } });
    expect(screen.getByRole("option", { name: "Refund (needs attention)" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "Pay" })).toBeTruthy();
    const button = screen.getByRole("button", { name: "1 use case needs attention" });
    // Its words fold away in a middling window, as Export's do (bars.css), leaving the icon and its name.
    expect(button.getAttribute("aria-label")).toBe("1 use case needs attention");
    expect(button.querySelector(".act-words")?.textContent).toBe("1 use case needs attention");
    expect(button.querySelector("svg.icon")).toBeTruthy();
    await userEvent.click(button);
    expect(onOpen).toHaveBeenCalledOnce();
  });
});

describe("TopBar's other controls", () => {
  it("opens a folder or finds use cases from the project's menu", async () => {
    const onOpenFolder = vi.fn<() => void>();
    const onFindUseCases = vi.fn<() => void>();
    const onCatalog = vi.fn<() => void>();
    renderBar({ onOpenFolder, onFindUseCases, onCatalog });
    const projectMenu = screen.getByRole("button", { name: "Project: shop" });
    expect(projectMenu.getAttribute("aria-haspopup")).toBe("menu");
    expect(projectMenu.textContent).toBe("shop");
    await userEvent.click(projectMenu);
    const menu = screen.getByRole("menu", { name: "Project" });
    expect(
      within(menu)
        .getAllByRole("menuitem")
        .map((i) => i.textContent),
    ).toEqual(["Open folder…", "Find use cases", "Catalog"]);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onFindUseCases).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(projectMenu);
    await userEvent.click(projectMenu);
    await userEvent.click(screen.getByRole("menuitem", { name: "Open folder…" }));
    expect(onOpenFolder).toHaveBeenCalledOnce();
    await userEvent.click(projectMenu);
    await userEvent.click(screen.getByRole("menuitem", { name: "Catalog" }));
    expect(onCatalog).toHaveBeenCalledOnce();
  });

  it("offers Open folder as a button with no folder open, and no More menu with nothing in it", async () => {
    const onOpenFolder = vi.fn<() => void>();
    renderBar({ project: null, canExport: false, onOpenFolder });
    await userEvent.click(screen.getByRole("button", { name: "Open folder…" }));
    expect(onOpenFolder).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: "Export" })).toBeNull();
    expect(screen.queryByRole("button", { name: "More" })).toBeNull();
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
    expect(screen.queryByRole("button", { name: "Stop comparing" })).toBeNull();
  });

  it("shows the commit compared with as a chip, and stops comparing", async () => {
    const setSinceId = vi.fn<(id: string) => void>();
    const commits = [commit("aaaaaaaa1", "now"), commit("bbbbbbbb2", "before")];
    renderBar({ comparing: { commits, sinceId: "bbbbbbbb2", setSinceId, since: null } });
    const picker = screen.getByRole("combobox", { name: "Compare with" });
    if (!(picker instanceof HTMLSelectElement)) throw new Error("the compare picker is not a select");
    expect(picker.selectedOptions[0]?.textContent).toBe("Since bbbbbbb");
    expect(screen.getByRole("option", { name: "aaaaaaa (checked out) now" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Stop comparing" }));
    expect(setSinceId).toHaveBeenCalledExactlyOnceWith("");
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

describe("TopBar in a narrow window", () => {
  beforeEach(() => {
    vi.stubGlobal("matchMedia", (q: string) => ({
      matches: q === NARROW,
      addEventListener: (): void => {},
      removeEventListener: (): void => {},
    }));
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const search = (): Props["search"] => ({
    find: (): Promise<Hit[]> => Promise.resolve([]),
    kindOf: (): BoxKind => "function",
    onJump: (): void => {},
  });

  it("folds search into a button that opens the field over the toolbar, and closes it with Escape", async () => {
    renderBar({ search: search() });
    expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
    const field = screen.getByRole("combobox", { name: "Find a function or datum" });
    expect(document.activeElement).toBe(field);
    expect(screen.queryByRole("combobox", { name: "Use case" })).toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
    expect(screen.getByRole("combobox", { name: "Use case" })).toBeTruthy();
  });

  it("offers no search when there is none, as while a preview is on the canvas", () => {
    renderBar({ search: null });
    expect(screen.queryByRole("button", { name: "Find a function or datum" })).toBeNull();
    fireEvent.keyDown(document.body, { key: "/" });
    expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
  });

  it("opens search with / and Cmd+K, and closes it from its close button", async () => {
    renderBar({ search: search() });
    fireEvent.keyDown(document.body, { key: "/" });
    expect(screen.getByRole("combobox", { name: "Find a function or datum" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Close search" }));
    expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
    fireEvent.keyDown(document.body, { key: "k", metaKey: true });
    expect(screen.getByRole("combobox", { name: "Find a function or datum" })).toBeTruthy();
  });

  it("gives the focus back to the search button after Escape or the close button", async () => {
    renderBar({ search: search() });
    await userEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Find a function or datum" }));
    await userEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
    await userEvent.click(screen.getByRole("button", { name: "Close search" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Find a function or datum" }));
  });

  it("gives the focus back to the search button when search closes empty with the focus on its close button", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      renderBar({ search: search() });
      fireEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
      const field = screen.getByRole("combobox", { name: "Find a function or datum" });
      screen.getByRole("button", { name: "Close search" }).focus();
      fireEvent.blur(field);
      await act(() => vi.advanceTimersByTimeAsync(200));
      expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Find a function or datum" }));
    } finally {
      vi.useRealTimers();
    }
  });

  it("leaves the focus where it went when search closes because it was left empty", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      renderBar({ search: search() });
      fireEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
      const field = screen.getByRole("combobox", { name: "Find a function or datum" });
      const elsewhere = document.createElement("button");
      document.body.append(elsewhere);
      elsewhere.focus();
      fireEvent.blur(field);
      await act(() => vi.advanceTimersByTimeAsync(200));
      expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
      expect(document.activeElement).toBe(elsewhere);
      elsewhere.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("switches to the other mode with one button", async () => {
    const onMode = vi.fn<(m: "diagram" | "outline") => void>();
    renderBar({ mode: "diagram", onMode });
    expect(screen.queryByRole("group", { name: "Show as" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Show as outline" }));
    expect(onMode).toHaveBeenCalledExactlyOnceWith("outline");
    cleanup();
    renderBar({ mode: "outline", onMode });
    expect(screen.getByRole("button", { name: "Show as diagram" })).toBeTruthy();
  });

  it("puts the export formats in the More menu", async () => {
    const onExport = vi.fn<(f: "mermaid" | "svg" | "json") => void>();
    renderBar({ onExport });
    expect(screen.queryByRole("button", { name: "Export" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual([
      "Export as Mermaid (Markdown)",
      "Export as SVG image",
      "Export as JSON",
    ]);
    await userEvent.click(screen.getByRole("menuitem", { name: "Export as SVG image" }));
    expect(onExport).toHaveBeenCalledExactlyOnceWith("svg");
  });

  it("exports from the More menu while an analysis runs, as the Export menu does in a wider window", async () => {
    const onExport = vi.fn<(f: "mermaid" | "svg" | "json") => void>();
    renderBar({ busy: true, onExport });
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Export as JSON" }));
    expect(onExport).toHaveBeenCalledExactlyOnceWith("json");
  });

  it("forgets an open search when the window widens, so narrowing again does not reopen it", async () => {
    const listeners = new Set<() => void>();
    const media = {
      matches: true,
      addEventListener: (_: string, f: () => void): void => {
        listeners.add(f);
      },
      removeEventListener: (_: string, f: () => void): void => {
        listeners.delete(f);
      },
    };
    vi.stubGlobal("matchMedia", (): typeof media => media);
    const resize = (narrow: boolean): void => {
      act(() => {
        media.matches = narrow;
        for (const f of listeners) f();
      });
    };
    renderBar({ search: search() });
    await userEvent.click(screen.getByRole("button", { name: "Find a function or datum" }));
    resize(false);
    resize(true);
    expect(screen.queryByRole("combobox", { name: "Find a function or datum" })).toBeNull();
    expect(screen.getByRole("button", { name: "Find a function or datum" })).toBeTruthy();
  });
});
