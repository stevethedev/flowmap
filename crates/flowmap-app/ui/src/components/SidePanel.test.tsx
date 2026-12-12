// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { PANEL } from "../model/panel";
import { SidePanel } from "./SidePanel";

afterEach(cleanup);

function Harness(): React.JSX.Element {
  const [width, setWidth] = useState(360);
  return (
    <SidePanel width={width} onWidth={setWidth}>
      <p>inside</p>
    </SidePanel>
  );
}

describe("SidePanel's separator", () => {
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
});
