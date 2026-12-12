// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppUpdate, UpdateState } from "../hooks/useAppUpdate";
import type { UpdateOffer } from "../types";
import { UpdateBanner } from "./UpdateBanner";

afterEach(cleanup);

const offer: UpdateOffer = { version: "0.2.0", current: "0.1.0", notes: "<img src=x onerror=alert(1)> New things" };

function updates(state: UpdateState): AppUpdate {
  return { state, check: vi.fn(), install: vi.fn() };
}

describe("The update banner", () => {
  it("shows nothing until there is an update", () => {
    for (const state of [{ status: "idle" }, { status: "checking" }, { status: "current" }] as const) {
      const { container } = render(<UpdateBanner updates={updates(state)} />);
      expect(container.innerHTML).toBe("");
      cleanup();
    }
  });

  it("offers the new version, says which one is running, and installs it", async () => {
    const u = updates({ status: "available", update: offer });
    render(<UpdateBanner updates={u} />);
    expect(screen.getByRole("status").textContent).toBe("Flowmap 0.2.0 is available · you have 0.1.0");
    await userEvent.click(screen.getByRole("button", { name: "Install and restart" }));
    expect(u.install).toHaveBeenCalledTimes(1);
  });

  it("shows the release notes as text, never as HTML", () => {
    const { container } = render(<UpdateBanner updates={updates({ status: "available", update: offer })} />);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText(/onerror/).tagName).toBe("P");
  });

  it("goes away on Later", async () => {
    const { container } = render(<UpdateBanner updates={updates({ status: "available", update: offer })} />);
    await userEvent.click(screen.getByRole("button", { name: "Later" }));
    expect(container.innerHTML).toBe("");
  });

  it("shows the download's progress, also when its size is unknown", () => {
    const { rerender } = render(<UpdateBanner updates={updates({ status: "installing", update: offer, percent: 40 })} />);
    expect(screen.getByRole("progressbar").getAttribute("value")).toBe("40");
    expect(screen.getByText(/40%/)).toBeTruthy();
    rerender(<UpdateBanner updates={updates({ status: "installing", update: offer, percent: null })} />);
    expect(screen.getByRole("progressbar").hasAttribute("value")).toBe(false);
    expect(screen.getByText(/Downloading/)).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("alerts when the install failed, and offers to try again", async () => {
    const u = updates({ status: "failed", message: "The update didn't install: offline", update: offer });
    render(<UpdateBanner updates={u} />);
    expect(screen.getByRole("alert").textContent).toContain("The update didn't install: offline");
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(u.install).toHaveBeenCalledTimes(1);
  });

  it("leaves a failed check to the status strip", () => {
    const { container } = render(<UpdateBanner updates={updates({ status: "failed", message: "Couldn't check for updates: offline" })} />);
    expect(container.innerHTML).toBe("");
  });
});
