import { describe, expect, it } from "vitest";
import type { DraftChild, GroupDraft, VisibleBox } from "../types";
import { editOf, formOf, formProblem, groupable, isPickClick, pickToggle, pickedParent, tickable, toggled } from "./groups";
import { box } from "./test-data";

const boxes: VisibleBox[] = [
  box(".", { kind: "system", open: true }),
  box("crates/", { kind: "folder", parent: ".", open: true }),
  box("crates/a/", { kind: "folder", parent: "crates/" }),
  box("crates/b/", { kind: "folder", parent: "crates/" }),
  box("crates/c.rs", { kind: "file", parent: "crates/" }),
  box("docs/", { kind: "folder", parent: "." }),
  box("group:crates/|core", { kind: "group", parent: "crates/", open: true }),
  box("crates/d/", { kind: "folder", parent: "group:crates/|core" }),
  box("crates/c.rs#f", { kind: "function", parent: "crates/c.rs" }),
  box("actor:User", { kind: "actor" }),
];
const boxOf = new Map(boxes.map((b) => [b.id, b]));
const can = (id: string): boolean => {
  const b = boxOf.get(id);
  return b !== undefined && groupable(b, boxOf);
};

const child = (id: string, over: Partial<DraftChild> = {}): DraftChild => ({
  id,
  label: id,
  kind: "folder",
  held_by: null,
  by_pattern: null,
  ...over,
});

const draft = (over: Partial<GroupDraft> = {}): GroupDraft => ({
  parent: "crates/",
  label: "crates",
  children: [child("crates/a/"), child("crates/b/"), child("crates/c.rs", { kind: "file" }), child("crates/d/", { held_by: "Core" })],
  ticked: [],
  group: null,
  ...over,
});

describe("picking boxes for a group", () => {
  it("only takes folders and files straight inside the system or a folder", () => {
    expect(["crates/", "crates/a/", "crates/c.rs", "docs/"].every(can)).toBe(true);
    // Already in a group, a function, an actor, the system: none.
    expect(["crates/d/", "crates/c.rs#f", "actor:User", "."].some(can)).toBe(false);
  });

  it("adds siblings, lets one go when clicked again, and starts again with another parent's box", () => {
    let picked = pickToggle([], "crates/a/", boxOf);
    picked = pickToggle(picked, "crates/c.rs", boxOf);
    expect(picked).toEqual(["crates/a/", "crates/c.rs"]);
    expect(pickedParent(picked, boxOf)).toBe("crates/");
    expect(pickToggle(picked, "crates/a/", boxOf)).toEqual(["crates/c.rs"]);
    expect(pickToggle(picked, "docs/", boxOf)).toEqual(["docs/"]);
    expect(pickToggle(picked, "crates/c.rs#f", boxOf)).toBe(picked);
    expect(pickToggle(picked, "gone/", boxOf)).toBe(picked);
    expect(pickedParent([], boxOf)).toBeNull();
  });
});

describe("a click that picks", () => {
  it("holds Shift, Cmd or Ctrl; a plain click selects", () => {
    const click = { shiftKey: false, metaKey: false, ctrlKey: false };
    expect(isPickClick(click)).toBe(false);
    expect(
      [
        { ...click, shiftKey: true },
        { ...click, metaKey: true },
        { ...click, ctrlKey: true },
      ].every(isPickClick),
    ).toBe(true);
  });
});

describe("the group panel's form", () => {
  it("starts with the picked boxes it can hold ticked", () => {
    const f = formOf(draft(), ["crates/a/", "crates/d/", "elsewhere/"]);
    expect([...f.ticked]).toEqual(["crates/a/"]);
    expect(f.name).toBe("");
    expect(formProblem(f)).toBe("Name the group.");
    expect(formProblem({ ...f, name: "  " })).toBe("Name the group.");
    expect(formProblem({ ...toggled(f, "crates/a/"), name: "Core" })).toBe("Tick at least one box.");
    expect(formProblem({ ...f, name: "Core" })).toBeNull();
  });

  it("starts an edit from the group as written, its patterns kept", () => {
    const d = draft({
      ticked: ["crates/a/"],
      children: [child("crates/a/"), child("crates/b/", { by_pattern: "b*" })],
      group: { id: "group:crates/|core", name: "Core", note: "The middle", kept: ["b*"] },
    });
    const f = formOf(d, []);
    expect([f.name, f.note, [...f.ticked], f.kept]).toEqual(["Core", "The middle", ["crates/a/"], ["b*"]]);
    expect(tickable(d.children[1])).toBe(false);
    // Only a pattern left still holds something.
    expect(formProblem(toggled(f, "crates/a/"))).toBeNull();
    expect(editOf(d, { ...f, note: " " })).toEqual({
      parent: "crates/",
      group: "group:crates/|core",
      name: "Core",
      note: null,
      members: ["crates/a/"],
      kept: ["b*"],
    });
  });

  it("sends ticked boxes in the panel's order, the name and note trimmed", () => {
    const d = draft();
    const f = toggled(toggled({ ...formOf(d, []), name: " Core ", note: " Shared code\n" }, "crates/c.rs"), "crates/a/");
    expect(editOf(d, f)).toEqual({
      parent: "crates/",
      group: null,
      name: "Core",
      note: "Shared code",
      members: ["crates/a/", "crates/c.rs"],
      kept: [],
    });
  });
});
