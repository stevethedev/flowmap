// Upkeep (design: Teaching Flowmap): use cases that no longer find their code, and line sites
// that would survive edits above them as key sites.
import type { Health, Repoint } from "../types";
import { afterRemoving } from "./cases";
import { plural } from "./since";

/** The use cases whose entry or site finds nothing. */
export function broken(all: readonly Health[]): Health[] {
  return all.filter((h) => h.problem !== null);
}

/** "2 use cases need attention". */
export function attentionLabel(n: number): string {
  return `${plural(n, "use case", "use cases")} ${n === 1 ? "needs" : "need"} attention`;
}

/** The working use cases offered a key site, once. */
export function keyOffers(all: readonly Health[]): Health[] {
  return all.filter((h) => h.problem === null && h.key_site !== null);
}

/** What the toolbar says about the use cases' health, or null when there is nothing to do. */
export function attention(all: readonly Health[]): string | null {
  const n = broken(all).length;
  if (n > 0) return attentionLabel(n);
  const k = keyOffers(all).length;
  if (k > 0) return `${plural(k, "line site", "line sites")} could be ${k === 1 ? "a key site" : "key sites"}`;
  return null;
}

/** A TOML string, as Flowmap writes one. */
const quoted = (s: string): string => JSON.stringify(s);

/** The `site` lines of use-cases.toml before and after, as a diff. */
export function siteDiff(before: string | null, after: string | null): string[] {
  return [...(before === null ? [] : [`- site = ${quoted(before)}`]), ...(after === null ? [] : [`+ site = ${quoted(after)}`])];
}

/** What the canvas does once a use case is removed: the system view is drawn again, the removed one gives way to its
 * neighbour, another one stays, and with none left nothing is shown. */
export type AfterRemove =
  { readonly kind: "system" } | { readonly kind: "run"; readonly id: string } | { readonly kind: "stay" } | { readonly kind: "none" };

export function afterRemove(
  before: readonly { id: string }[],
  now: readonly { id: string }[],
  shown: string,
  inSystem: boolean,
): AfterRemove {
  if (inSystem) return { kind: "system" };
  const next = afterRemoving(before, now, shown);
  if (next === null) return { kind: "none" };
  return next === shown ? { kind: "stay" } : { kind: "run", id: next };
}

/** Whether a re-pointed use case is run again: a key site changes nothing on screen unless it is the one shown. */
export function rerunsAfterRepoint(to: Repoint, id: string, shown: string): boolean {
  return to.kind !== "key" || id === shown;
}

const PREFIX = "repair:";

/** The id a repair is tried by, beside suggestions' ids. */
export function repairKey(useCase: string, nth: number): string {
  return `${PREFIX}${useCase}:${String(nth)}`;
}

export function isRepairKey(id: string): boolean {
  return id.startsWith(PREFIX);
}

/** The use case and candidate a repair key names, or null. */
export function ofRepairKey(id: string): { useCase: string; nth: number } | null {
  if (!isRepairKey(id)) return null;
  const rest = id.slice(PREFIX.length);
  const cut = rest.lastIndexOf(":");
  const nth = Number(rest.slice(cut + 1));
  if (cut <= 0 || !Number.isInteger(nth) || rest.slice(cut + 1) === "") return null;
  return { useCase: rest.slice(0, cut), nth };
}

/** Asks again and again, taking only the newest answer: a check that ends after a newer one began is dropped. */
export interface NewestOnly<T> {
  readonly ask: (ask: () => Promise<T>, take: (t: T) => void, fail: () => void) => void;
  /** Drops every answer still to come. */
  readonly drop: () => void;
}

export function newestOnly<T>(): NewestOnly<T> {
  let asked = 0;
  return {
    ask: (ask, take, fail): void => {
      asked += 1;
      const mine = asked;
      ask().then(
        (t) => {
          if (mine === asked) take(t);
        },
        () => {
          if (mine === asked) fail();
        },
      );
    },
    drop: (): void => {
      asked += 1;
    },
  };
}
