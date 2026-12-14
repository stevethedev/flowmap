/** Anything with a use case's id, such as a `UseCaseSummary`. */
interface HasId {
  readonly id: string;
}

/**
 * The use case to show after the list changed from `before` to `now`, `id` being the one shown:
 * `id` while it is still there; else the nearest case after it in `before` that is still there,
 * else the nearest before it; `null` when none is left.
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
  return (after ?? prior)?.id ?? null;
}
