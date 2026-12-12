// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CanvasZoom, ZOOM, ZoomControls } from "./ZoomControls";

// CanvasZoom drives React Flow's camera; here a fake one records what each control asks for.
const camera = vi.hoisted(() => ({
  zoomIn: vi.fn<(o?: { duration?: number }) => Promise<boolean>>(() => Promise.resolve(true)),
  zoomOut: vi.fn<(o?: { duration?: number }) => Promise<boolean>>(() => Promise.resolve(true)),
  zoomTo: vi.fn<(z: number, o?: { duration?: number }) => Promise<boolean>>(() => Promise.resolve(true)),
  fitView: vi.fn<(o?: { duration?: number }) => Promise<boolean>>(() => Promise.resolve(true)),
}));
vi.mock("@xyflow/react", () => ({
  useReactFlow: (): typeof camera => camera,
  useViewport: (): { x: number; y: number; zoom: number } => ({ x: 0, y: 0, zoom: 1 }),
  Panel: ({ children }: { children: React.ReactNode }): React.ReactNode => children,
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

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

describe("the canvas's zoom controls", () => {
  it("snap when reduced motion is asked for after they were drawn", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    render(<CanvasZoom />);
    await userEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(camera.zoomIn).toHaveBeenLastCalledWith({ duration: 200 });
    // The setting changes while the diagram sits still: nothing draws the controls again.
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    await userEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(camera.zoomIn).toHaveBeenLastCalledWith({ duration: 0 });
  });
});
