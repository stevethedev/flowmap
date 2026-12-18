import type { Commit, Comparison } from "../types";

/** How a box differs from the earlier commit: new, changed, or closed with a change inside. */
export type BoxSince = "added" | "changed" | "inside";

/** How an exchange differs, and for a changed one what it gave and got then. */
export interface ExchangeSince {
  readonly change: "added" | "changed";
  readonly was: { readonly given: readonly string[]; readonly got: readonly string[] } | null;
}

/** What a view is marked against: an earlier commit, or the diagram before a taught entry. */
export type Against = Pick<Commit, "short" | "title">;

/** What differs from an earlier commit, by box and by exchange (design: Comparing commits). */
export interface Since {
  readonly commit: Against;
  readonly boxes: ReadonlyMap<string, BoxSince>;
  /** By `xkey`. */
  readonly exchanges: ReadonlyMap<string, ExchangeSince>;
  readonly cmp: Comparison;
}

/** The badge a box or a line wears. */
export const SINCE_BADGE: Readonly<Record<BoxSince, string>> = { added: "new", changed: "changed", inside: "changed inside" };

/** An exchange by what it is, not its place in a list: the same in both analyses. */
export function xkey(asker: string, answerer: string, given: readonly string[], got: readonly string[]): string {
  return `${asker}>${answerer}:${given.join(",")}=>${got.join(",")}`;
}

export function sinceOf(commit: Against, cmp: Comparison): Since {
  const boxes = new Map<string, BoxSince>();
  for (const b of cmp.boxes) if (b.change === "added") boxes.set(b.id, "added");
  for (const id of cmp.changed) boxes.set(id, "changed");
  for (const id of cmp.inside) if (!boxes.has(id)) boxes.set(id, "inside");
  const exchanges = new Map<string, ExchangeSince>();
  for (const x of cmp.exchanges) {
    if (x.change === "removed") continue;
    exchanges.set(xkey(x.asker, x.answerer, x.given, x.got), {
      change: x.change,
      was: x.change === "changed" ? { given: x.was_given, got: x.was_got } : null,
    });
  }
  return { commit, boxes, exchanges, cmp };
}

/** "1 box" or "2 boxes". */
export const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

/** The side panel's one-sentence count of what differs. */
export function sinceSentence(cmp: Comparison): string {
  const lines = (change: string): number => cmp.exchanges.filter((x) => x.change === change).length;
  const added = cmp.boxes.filter((b) => b.change === "added").length;
  const gone = cmp.boxes.filter((b) => b.change === "removed").length + lines("removed");
  const boxes = `${added} new and ${cmp.changed.length} changed ${added + cmp.changed.length === 1 ? "box" : "boxes"}`;
  const exchanges = `${lines("added")} new and ${lines("changed")} changed ${lines("added") + lines("changed") === 1 ? "line" : "lines"}`;
  const inside = cmp.inside.length > 0 ? `, ${plural(cmp.inside.length, "closed box", "closed boxes")} changed inside` : "";
  return `${boxes}, ${exchanges}, ${gone} gone${inside}.`;
}

/**
 * Whether the view on screen is a use case's own diagram, so it can be compared with a commit: not the
 * system view, and not a suggestion tried on top of it (its boxes are not the saved use case's).
 */
export function comparable(on: { readonly useCase: string; readonly inSystem: boolean; readonly tried: string | null }): boolean {
  return on.useCase !== "" && !on.inSystem && on.tried === null;
}

/**
 * Whether boxes wear the marks for calls Flowmap cannot see into: those come from the use case as
 * analyzed, so not on a preview of a taught entry nor on a tried suggestion.
 */
export function marksUnknown(on: { readonly previewing: boolean; readonly tried: string | null }): boolean {
  return !on.previewing && on.tried === null;
}
