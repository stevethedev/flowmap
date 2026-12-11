// How data and exchanges read on screen: sets in braces, ∅ for nothing (design: Labels).

export const EMPTY = "∅";

/** `{a, b, c, +4}`: at most `max` items, then how many more. */
export function fmtSet(items: readonly string[], max = 3): string {
  if (items.length === 0) return EMPTY;
  const shown = items.slice(0, max);
  const more = items.length - shown.length;
  return `{${shown.join(", ")}${more > 0 ? `, +${more}` : ""}}`;
}

export function edgeLabel(given: readonly string[], got: readonly string[]): [string, string] {
  return [`Exchange ${fmtSet(given)}`, `For ${fmtSet(got)}`];
}

/** `when …`, cut to fit a label. */
export function whenLabel(when: string | null): string | null {
  if (!when) return null;
  return when.length > 40 ? `when ${when.slice(0, 39)}…` : `when ${when}`;
}
