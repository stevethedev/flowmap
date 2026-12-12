// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { StatusStrip, type Status } from "./StatusStrip";

afterEach(cleanup);

function renderStatus(status: Status): void {
  render(<StatusStrip status={status} stale={null} onStale={() => {}} />);
}

describe("The status strip", () => {
  it("is a polite live region for news", () => {
    renderStatus({ text: "Tier 2 · 220 ms", tone: "info" });
    expect(screen.getByRole("status").textContent).toBe("Tier 2 · 220 ms");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("is an alert, marked as an error, when something failed", () => {
    renderStatus({ text: "Error: tsc did not start", tone: "error" });
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe("Error: tsc did not start");
    expect(alert.classList.contains("is-error")).toBe(true);
  });

  it("shows the whole message on hover, since a long one is cut short to fit", () => {
    const text = "Error: could not export to /a/long/path/that/does/not/fit/in/the/strip.svg: permission denied";
    renderStatus({ text, tone: "error" });
    expect(screen.getByRole("alert").getAttribute("title")).toBe(text);
    renderStatus({ text: "Tier 2 · 220 ms", tone: "info" });
    expect(screen.getByRole("status").getAttribute("title")).toBe("Tier 2 · 220 ms");
  });
});
