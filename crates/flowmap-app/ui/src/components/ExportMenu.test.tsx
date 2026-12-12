// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ExportMenu, type ExportFormat } from "./ExportMenu";

afterEach(cleanup);

function setup(): { onExport: (f: ExportFormat) => void; button: HTMLElement } {
  const onExport = vi.fn<(f: ExportFormat) => void>();
  render(<ExportMenu onExport={onExport} />);
  return { onExport, button: screen.getByRole("button", { name: "Export" }) };
}

describe("ExportMenu", () => {
  it("carries an icon and its name, so a narrow toolbar can show the icon alone", () => {
    const { button } = setup();
    expect(button.querySelector("svg.icon")).not.toBeNull();
    expect(button.querySelector(".act-words")?.textContent).toBe("Export");
  });

  it("is a button that opens a menu, not a choice that acts on every arrow", async () => {
    const { onExport, button } = setup();
    expect(button.getAttribute("aria-haspopup")).toBe("menu");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    button.focus();
    await userEvent.keyboard("{ArrowUp}{Tab}");
    expect(onExport).not.toHaveBeenCalled();
  });

  it("opens on click with the first format focused", async () => {
    const { button } = setup();
    await userEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Mermaid (Markdown)", "SVG image", "JSON"]);
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Mermaid (Markdown)" }));
  });

  it("picks with the arrows and Enter, then closes and gives the focus back", async () => {
    const { onExport, button } = setup();
    await userEvent.click(button);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onExport).toHaveBeenCalledExactlyOnceWith("svg");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
  });

  it("wraps around, and End and Home go to the ends", async () => {
    const { button } = setup();
    await userEvent.click(button);
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement?.textContent).toBe("JSON");
    await userEvent.keyboard("{Home}");
    expect(document.activeElement?.textContent).toBe("Mermaid (Markdown)");
    await userEvent.keyboard("{End}");
    expect(document.activeElement?.textContent).toBe("JSON");
  });

  it("closes with Escape or a click elsewhere, exporting nothing", async () => {
    const { onExport, button } = setup();
    await userEvent.click(button);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
    await userEvent.click(button);
    await userEvent.click(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(onExport).not.toHaveBeenCalled();
  });

  it("opens from the keyboard with Down", async () => {
    const { button } = setup();
    button.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(screen.getByRole("menu")).toBeTruthy();
  });

  it("exports on a click", async () => {
    const { onExport, button } = setup();
    await userEvent.click(button);
    await userEvent.click(screen.getByRole("menuitem", { name: "JSON" }));
    expect(onExport).toHaveBeenCalledExactlyOnceWith("json");
  });
});
