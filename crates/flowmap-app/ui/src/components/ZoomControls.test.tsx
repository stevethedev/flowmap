// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ZOOM, ZoomControls } from "./ZoomControls";

afterEach(cleanup);

function setup(zoom: number): Record<"onOut" | "onIn" | "onFit" | "onReset", ReturnType<typeof vi.fn<() => void>>> {
  const calls = { onOut: vi.fn<() => void>(), onIn: vi.fn<() => void>(), onFit: vi.fn<() => void>(), onReset: vi.fn<() => void>() };
  render(<ZoomControls zoom={zoom} {...calls} />);
  return calls;
}

describe("ZoomControls", () => {
  it("shows the zoom as a percentage, which goes back to 100%", async () => {
    const { onReset } = setup(0.854);
    const level = screen.getByRole("button", { name: "Zoom 85%, back to 100%" });
    expect(level.textContent).toBe("85%");
    await userEvent.click(level);
    expect(onReset).toHaveBeenCalledOnce();
  });

  it("zooms out, in, and fits, as one named group", async () => {
    const { onOut, onIn, onFit } = setup(1);
    const group = screen.getByRole("group", { name: "Zoom" });
    await userEvent.click(within(group).getByRole("button", { name: "Zoom out" }));
    await userEvent.click(within(group).getByRole("button", { name: "Zoom in" }));
    await userEvent.click(within(group).getByRole("button", { name: "Fit the diagram" }));
    expect(onOut).toHaveBeenCalledOnce();
    expect(onIn).toHaveBeenCalledOnce();
    expect(onFit).toHaveBeenCalledOnce();
  });

  it("cannot zoom past its limits", () => {
    setup(ZOOM.max);
    expect(screen.getByRole("button", { name: "Zoom in" })).toHaveProperty("disabled", true);
    expect(screen.getByRole("button", { name: "Zoom out" })).toHaveProperty("disabled", false);
    cleanup();
    setup(ZOOM.min);
    expect(screen.getByRole("button", { name: "Zoom out" })).toHaveProperty("disabled", true);
  });
});
