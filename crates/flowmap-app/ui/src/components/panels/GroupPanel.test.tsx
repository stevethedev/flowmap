// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { GroupDraft, GroupEdit } from "../../types";
import { GroupPanel } from "./GroupPanel";

afterEach(cleanup);

const draft: GroupDraft = {
  parent: "crates/",
  label: "crates",
  children: [
    { id: "crates/core/", label: "core/", kind: "folder", held_by: null, by_pattern: null },
    { id: "crates/model/", label: "model/", kind: "folder", held_by: null, by_pattern: null },
    { id: "crates/cli/", label: "cli/", kind: "folder", held_by: "Front", by_pattern: null },
  ],
  ticked: [],
  group: null,
};

const box = (name: string): HTMLInputElement => screen.getByRole<HTMLInputElement>("checkbox", { name: new RegExp(`^${name}`) });

describe("GroupPanel", () => {
  it("ticks the picked boxes and leaves a box another group holds alone", () => {
    render(<GroupPanel draft={draft} problem={null} picked={["crates/core/", "crates/cli/"]} onSave={vi.fn()} onClose={vi.fn()} />);
    expect(box("core").checked).toBe(true);
    expect(box("model").checked).toBe(false);
    expect([box("cli").checked, box("cli").disabled]).toEqual([false, true]);
    expect(screen.getByText("in Front")).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Make group" }).disabled).toBe(true);
    expect(screen.getByText("Name the group.")).toBeTruthy();
  });

  it("sends the name, the note and the ticked boxes, and says why it was not saved", async () => {
    const onSave = vi.fn<(e: GroupEdit) => Promise<string | null>>(() =>
      Promise.resolve("groups.toml: changed since it was read; look again"),
    );
    render(<GroupPanel draft={draft} problem={null} picked={[]} onSave={onSave} onClose={vi.fn()} />);
    await userEvent.type(screen.getByLabelText("Name"), "Analysis");
    await userEvent.type(screen.getByLabelText("Note (optional)"), "What it finds");
    expect(screen.getByText("Tick at least one box.")).toBeTruthy();
    await userEvent.click(box("model"));
    await userEvent.click(box("core"));
    await userEvent.click(screen.getByRole("button", { name: "Make group" }));
    expect(onSave).toHaveBeenCalledWith({
      parent: "crates/",
      group: null,
      name: "Analysis",
      note: "What it finds",
      members: ["crates/core/", "crates/model/"],
      kept: [],
    });
    expect(screen.getByRole("alert").textContent).toContain("changed since");
  });

  it("edits a group as written, keeping or dropping its patterns", async () => {
    const onSave = vi.fn<(e: GroupEdit) => Promise<string | null>>(() => Promise.resolve(null));
    const editing: GroupDraft = {
      ...draft,
      children: [
        { id: "crates/core/", label: "core/", kind: "folder", held_by: null, by_pattern: null },
        { id: "crates/model/", label: "model/", kind: "folder", held_by: null, by_pattern: "mod*" },
      ],
      ticked: ["crates/core/"],
      group: { id: "group:crates/|analysis", name: "Analysis", note: null, kept: ["mod*", "gone"] },
    };
    render(<GroupPanel draft={editing} problem={null} picked={[]} onSave={onSave} onClose={vi.fn()} />);
    expect(screen.getByRole("heading", { name: "Edit group" })).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("Analysis");
    expect([box("model").checked, box("model").disabled]).toEqual([true, true]);
    await userEvent.click(screen.getByRole("button", { name: "Remove gone" }));
    await userEvent.click(screen.getByRole("button", { name: "Save group" }));
    expect(onSave).toHaveBeenCalledWith(
      expect.objectContaining({ group: "group:crates/|analysis", members: ["crates/core/"], kept: ["mod*"] }),
    );
  });

  it("waits for the draft, or says why there is none", () => {
    const { rerender } = render(<GroupPanel draft={null} problem={null} picked={[]} onSave={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByText("Reading…")).toBeTruthy();
    rerender(
      <GroupPanel draft={null} problem="groups are made in the system or a folder" picked={[]} onSave={vi.fn()} onClose={vi.fn()} />,
    );
    expect(screen.getByRole("alert").textContent).toBe("groups are made in the system or a folder");
  });
});
