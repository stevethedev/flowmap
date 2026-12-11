// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { backend } from "../../backend";
import { renderInUi } from "../test-ui";
import { CodePlaces } from "./CodePlaces";

vi.mock("../../backend", () => ({
  backend: {
    codePlaces: vi.fn(() => Promise.resolve(["src/a.ts:3", "src/b.ts:9"])),
    openCode: vi.fn(() => Promise.resolve(null)),
    editors: vi.fn(() =>
      Promise.resolve({
        chosen: "vscode",
        known: [
          ["vscode", "VS Code"],
          ["zed", "Zed"],
        ],
      }),
    ),
    setEditor: vi.fn(() => Promise.resolve(null)),
  },
}));

afterEach(cleanup);

describe("CodePlaces", () => {
  it("lists where the box is written, each place opening the editor", async () => {
    renderInUi(<CodePlaces target={{ kind: "box", id: "src/a.ts#f" }} />);
    await userEvent.click(await screen.findByRole("button", { name: "src/b.ts:9" }));
    expect(backend.openCode).toHaveBeenCalledWith({ kind: "box", id: "src/a.ts#f" }, [], 1);
  });

  it("asks which editors there are once, not for every box selected, and keeps the one chosen", async () => {
    const first = renderInUi(<CodePlaces target={{ kind: "box", id: "a" }} />);
    const picker = await screen.findByRole("combobox", { name: "Opens in" });
    await userEvent.selectOptions(picker, "zed");
    expect(backend.setEditor).toHaveBeenCalledWith("zed");
    first.unmount();
    const asked = vi.mocked(backend.editors).mock.calls.length;
    renderInUi(<CodePlaces target={{ kind: "box", id: "b" }} />);
    expect(await screen.findByRole("combobox", { name: "Opens in" })).toHaveProperty("value", "zed");
    expect(vi.mocked(backend.editors).mock.calls.length).toBe(asked);
  });
});
