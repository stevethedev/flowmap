// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Health } from "../../types";
import { RepairPanel } from "./RepairPanel";

afterEach(cleanup);

const moved: Health = {
  id: "moved",
  entry: "old/place.ts#handle",
  site: null,
  problem: "old/place.ts is not in the folder",
  candidates: [{ entry: "now/place.ts#handle", site: null, why: "handle is in now/place.ts" }],
  key_site: null,
};
const lost: Health = { ...moved, id: "lost", candidates: [] };
const lined: Health = {
  ...moved,
  id: "lined",
  entry: "jobs.ts#main",
  site: "jobs.ts:4",
  problem: null,
  candidates: [],
  key_site: "jobs.ts:digest",
};

function setup(over: Partial<Parameters<typeof RepairPanel>[0]> = {}): Record<string, ReturnType<typeof vi.fn>> {
  const fns = {
    onTry: vi.fn(() => Promise.resolve(null)),
    onBack: vi.fn(),
    onRepoint: vi.fn(() => Promise.resolve(null)),
    onRemove: vi.fn(() => Promise.resolve(null)),
    onPick: vi.fn(),
    onDecline: vi.fn(() => Promise.resolve(null)),
  };
  render(
    <RepairPanel
      broken={[moved, lost]}
      offers={[lined]}
      titleOf={(id) => `Case ${id}`}
      tried={null}
      {...fns}
      onClose={vi.fn()}
      {...over}
    />,
  );
  return fns;
}

describe("RepairPanel", () => {
  it("says what broke and where it may have gone, with a preview before re-pointing", async () => {
    const f = setup();
    expect(within(screen.getByRole("region", { name: "Case moved" })).getByText("old/place.ts is not in the folder")).toBeTruthy();
    expect(screen.getByText("handle is in now/place.ts")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Preview now/place.ts#handle" }));
    expect(f.onTry).toHaveBeenCalledWith("moved", 0);
    await userEvent.click(screen.getByRole("button", { name: "Re-point Case moved to now/place.ts#handle" }));
    expect(f.onRepoint).toHaveBeenCalledWith("moved", { kind: "candidate", nth: 0 });
  });

  it("lets the person pick the function when the code names no place, or remove the use case", async () => {
    const f = setup();
    expect(screen.getByText("Nothing in the code says where it went.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Pick a function for Case lost" }));
    expect(f.onPick).toHaveBeenCalledWith("lost");
    await userEvent.click(screen.getByRole("button", { name: "Remove Case lost…" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove Case lost" }));
    expect(f.onRemove).toHaveBeenCalledWith("lost");
  });

  it("offers a key site once, with the change it makes", async () => {
    const f = setup();
    expect(screen.getByText("Make Case lined survive edits above it?")).toBeTruthy();
    expect(screen.getByText(/- site = "jobs.ts:4"/).textContent).toContain('+ site = "jobs.ts:digest"');
    await userEvent.click(screen.getByRole("button", { name: "Switch Case lined to its key site" }));
    expect(f.onRepoint).toHaveBeenCalledWith("lined", { kind: "key" });
    await userEvent.click(screen.getByRole("button", { name: "Keep the line site of Case lined" }));
    expect(f.onDecline).toHaveBeenCalledWith("lined");
  });

  it("goes back from a preview", async () => {
    const f = setup({ tried: "repair:moved:0" });
    await userEvent.click(screen.getByRole("button", { name: "Back to the diagram" }));
    expect(f.onBack).toHaveBeenCalledOnce();
  });
});
