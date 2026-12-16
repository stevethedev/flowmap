import type { VisibleBox } from "../bindings";

/** Anything with a use case's id, such as a `UseCaseSummary`. */
interface HasId {
  readonly id: string;
}

/**
 * The use case to show after the list changed from `before` to `now`, `id` being the one shown:
 * `id` while it is still there; else the nearest case after it in `before` that is still there,
 * else the nearest before it, else the first case in `now`; `null` only when `now` is empty.
 */
export function afterRemoving(before: readonly HasId[], now: readonly HasId[], id: string): string | null {
  const left = new Set(now.map((c) => c.id));
  if (left.has(id)) return id;
  const at = before.findIndex((c) => c.id === id);
  if (at < 0) return now.at(0)?.id ?? null;
  const after = before.slice(at + 1).find((c) => left.has(c.id));
  const prior = before
    .slice(0, at)
    .reverse()
    .find((c) => left.has(c.id));
  return (after ?? prior ?? now.at(0))?.id ?? null;
}

/**
 * Whether `next`, chosen by `afterRemoving` after the list changed from `before`, must be run: any case
 * but the one shown, and that one too when it was not in `before` (it is not running, whatever its id).
 */
export function mustRun(before: readonly HasId[], id: string, next: string): boolean {
  return next !== "" && (next !== id || !before.some((c) => c.id === id));
}

/** The status line for the system view `view`: how many use cases it joins. */
export function systemStatus(view: { readonly boxes: readonly Pick<VisibleBox, "kind">[] }): string {
  const n = view.boxes.filter((b) => b.kind === "usecase").length;
  return `System · ${n} use cases · open one to see its own diagram`;
}

/** Whether `e` is the error of a run that a newer one replaced: nothing to tell anyone. */
export function isSuperseded(e: unknown): boolean {
  return e === "superseded by a newer analysis";
}
