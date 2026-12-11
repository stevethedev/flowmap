// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";
import type { Opened } from "../types";
import { SYSTEM_CASE, TopBar } from "./TopBar";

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

function setup(): { onPickCase: Mock<(id: string) => void>; picker: HTMLSelectElement } {
  const onPickCase = vi.fn<(id: string) => void>();
  render(
    <TopBar
      project={project}
      useCase="pay"
      busy={false}
      canExport
      onPickCase={onPickCase}
      onExport={() => {}}
      onFindUseCases={() => {}}
      onOpenFolder={() => {}}
    />,
  );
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
});
