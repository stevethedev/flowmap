// Making groups in the app (design: Groups): which boxes can be picked together, and the group panel's form.
import type { DraftChild, GroupDraft, GroupEdit, VisibleBox } from "../types";

/** Whether `b` can go in a group: a folder or file directly in the system or a folder, not already in a group. */
export function groupable(b: VisibleBox, boxOf: ReadonlyMap<string, VisibleBox>): boolean {
  if (b.kind !== "folder" && b.kind !== "file") return false;
  const parent = b.parent === null ? undefined : boxOf.get(b.parent);
  return parent?.kind === "system" || parent?.kind === "folder";
}

/**
 * The boxes picked for a group after `id` is Shift- or Cmd-clicked: it joins them, or leaves them when it was
 * picked. A box of another parent starts a new pick, since a group's members are siblings; a box no group can
 * hold changes nothing.
 */
export function pickToggle(picked: readonly string[], id: string, boxOf: ReadonlyMap<string, VisibleBox>): readonly string[] {
  const b = boxOf.get(id);
  if (!b || !groupable(b, boxOf)) return picked;
  if (picked.includes(id)) return picked.filter((p) => p !== id);
  const head = picked.at(0);
  const first = head === undefined ? undefined : boxOf.get(head);
  return first && first.parent !== b.parent ? [id] : [...picked, id];
}

/** Whether a click picks a box for a group rather than selecting it: Shift, Cmd or Ctrl held. */
export function isPickClick(e: { readonly shiftKey: boolean; readonly metaKey: boolean; readonly ctrlKey: boolean }): boolean {
  return e.shiftKey || e.metaKey || e.ctrlKey;
}

/** The parent of the picked boxes, which the group would sit in. */
export function pickedParent(picked: readonly string[], boxOf: ReadonlyMap<string, VisibleBox>): string | null {
  const head = picked.at(0);
  return head === undefined ? null : (boxOf.get(head)?.parent ?? null);
}

/** The group panel's form: what the person typed and ticked. */
export interface GroupForm {
  readonly name: string;
  readonly note: string;
  readonly ticked: ReadonlySet<string>;
  /** Members of the edited group kept as written: patterns, and names this use case does not reach. */
  readonly kept: readonly string[];
}

/** Whether a child can be ticked or unticked: not held by another group or by a pattern. */
export function tickable(c: DraftChild): boolean {
  return c.held_by === null && c.by_pattern === null;
}

/** The form a draft starts with: the edited group as written, and the boxes picked on the canvas ticked. */
export function formOf(draft: GroupDraft, picked: readonly string[]): GroupForm {
  const pickable = new Set(draft.children.filter(tickable).map((c) => c.id));
  return {
    name: draft.group?.name ?? "",
    note: draft.group?.note ?? "",
    ticked: new Set([...draft.ticked, ...picked.filter((id) => pickable.has(id))]),
    kept: draft.group?.kept ?? [],
  };
}

/** The form with `id` ticked or unticked. */
export function toggled(form: GroupForm, id: string): GroupForm {
  const ticked = new Set(form.ticked);
  if (!ticked.delete(id)) ticked.add(id);
  return { ...form, ticked };
}

/** Why the form cannot be saved yet, or null. */
export function formProblem(form: GroupForm): string | null {
  if (form.name.trim() === "") return "Name the group.";
  if (form.ticked.size === 0 && form.kept.length === 0) return "Tick at least one box.";
  return null;
}

/** What a save sends: box ids in the draft's order, and the kept members. */
export function editOf(draft: GroupDraft, form: GroupForm): GroupEdit {
  const note = form.note.trim();
  return {
    parent: draft.parent,
    group: draft.group?.id ?? null,
    name: form.name.trim(),
    note: note === "" ? null : note,
    members: draft.children.filter((c) => form.ticked.has(c.id)).map((c) => c.id),
    kept: [...form.kept],
  };
}
