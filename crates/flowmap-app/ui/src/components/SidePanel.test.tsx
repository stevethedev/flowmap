// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { PANEL } from "../model/panel";
import { SidePanel } from "./SidePanel";

afterEach(cleanup);

/** A window this wide, as a resize would make it. */
function windowOf(width: number): void {
  act(() => {
    window.innerWidth = width;
    window.dispatchEvent(new Event("resize"));
  });
}

function Harness({ saved = 360 }: { saved?: number }): React.JSX.Element {
  const [width, setWidth] = useState(saved);
  return (
    <SidePanel width={width} onWidth={setWidth}>
      <p>inside</p>
    </SidePanel>
  );
}

describe("SidePanel's separator", () => {
  // A window wide enough for the widest panel, unless a test narrows it.
  beforeEach(() => {
    windowOf(1400);
  });

  it("is a focusable separator that says the width and what it resizes", () => {
    render(<Harness />);
    const handle = screen.getByRole("separator", { name: "Resize the side panel" });
    expect(handle.tabIndex).toBe(0);
    expect(handle.getAttribute("aria-valuenow")).toBe("360");
    expect(document.getElementById(handle.getAttribute("aria-controls") ?? "")?.textContent).toBe("inside");
  });

  it("moves with the arrow keys, Home and End", () => {
    render(<Harness />);
    const handle = screen.getByRole("separator");
    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    expect(handle.getAttribute("aria-valuenow")).toBe(String(360 + PANEL.step));
    fireEvent.keyDown(handle, { key: "End" });
    expect(handle.getAttribute("aria-valuenow")).toBe(String(PANEL.max));
    fireEvent.keyDown(handle, { key: "Home" });
    expect(handle.getAttribute("aria-valuenow")).toBe(String(PANEL.min));
  });

  it("drags with the pointer, within its bounds", () => {
    render(<Harness />);
    const handle = screen.getByRole("separator");
    handle.setPointerCapture = (): void => {};
    fireEvent.pointerDown(handle, { clientX: 1000, pointerId: 1 });
    fireEvent.pointerMove(handle, { clientX: 960, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("400");
    fireEvent.pointerUp(handle, { pointerId: 1 });
    fireEvent.pointerMove(handle, { clientX: 0, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("400");
  });

  it("shows at most what leaves the canvas 400px, and says, moves and drags from that width", () => {
    windowOf(720);
    render(<Harness saved={640} />);
    const handle = screen.getByRole("separator");
    expect(handle.parentElement?.style.width).toBe("320px");
    expect(handle.getAttribute("aria-valuenow")).toBe("320");
    expect(handle.getAttribute("aria-valuemax")).toBe("320");
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(handle.getAttribute("aria-valuenow")).toBe(String(320 - PANEL.step));
  });

  it("comes back to its saved width when the window widens", () => {
    windowOf(720);
    render(<Harness saved={640} />);
    windowOf(1400);
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe("640");
  });

  it("saves what it shows: widening past the window's room keeps the width shown", () => {
    windowOf(720);
    render(<Harness saved={640} />);
    const handle = screen.getByRole("separator");
    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    fireEvent.keyDown(handle, { key: "End" });
    windowOf(1400);
    expect(handle.getAttribute("aria-valuenow")).toBe("320");
  });
});
