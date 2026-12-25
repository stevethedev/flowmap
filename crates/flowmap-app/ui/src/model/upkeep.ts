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

/** What the canvas does once a use case is removed: the system view is drawn again while two or more are left (the
 * picker offers it no longer with one), the removed one gives way to its neighbour, another one stays, and with none
 * left nothing is shown. */
export type AfterRemove =
  { readonly kind: "system" } | { readonly kind: "run"; readonly id: string } | { readonly kind: "stay" } | { readonly kind: "none" };

export function afterRemove(
  before: readonly { id: string }[],
  now: readonly { id: string }[],
  shown: string,
  inSystem: boolean,
): AfterRemove {
  if (inSystem) return now.length > 1 ? { kind: "system" } : afterSystemGone(now);
  const next = afterRemoving(before, now, shown);
  if (next === null) return { kind: "none" };
  return next === shown ? { kind: "stay" } : { kind: "run", id: next };
}

/** What a removal shows once a newer run took the canvas meanwhile: that canvas stays (`null`), unless it is the system
 * view (`systemShown`) with one use case left or none, which the picker no longer offers. */
export function afterRemoveSuperseded(now: readonly { id: string }[], systemShown: boolean): AfterRemove | null {
  return systemShown && now.length <= 1 ? afterSystemGone(now) : null;
}

/** With one use case left or none, the picker offers no system view: the one left is shown, or nothing. */
function afterSystemGone(now: readonly { id: string }[]): AfterRemove {
  const left = now.at(0);
  return left === undefined ? { kind: "none" } : { kind: "run", id: left.id };
}

/** Whether a re-pointed use case is run again: a key site changes nothing on screen unless it is the one shown. */
export function rerunsAfterRepoint(to: Repoint, id: string, shown: string): boolean {
  return to.kind !== "key" || id === shown;
}

const PREFIX = "repair:";

/**
 * The id a repair is tried by, beside suggestions' ids: the use case and where the candidate
 * points, as Rust's `repair_id` writes it, so a check that lists the candidates in another order
 * never marks or tries the wrong one.
 */
export function repairKey(useCase: string, to: { readonly entry: string; readonly site: string | null }): string {
  return `${PREFIX}${useCase}:${to.entry}@${to.site ?? ""}`;
}

export function isRepairKey(id: string): boolean {
  return id.startsWith(PREFIX);
}

/** Whether the repair tried as `tried` is no longer one the check `found` offers, as Rust's `stale_repair` says:
 * then its preview goes. */
export function staleRepair(tried: string | null, found: readonly Health[]): boolean {
  return tried !== null && isRepairKey(tried) && !found.some((h) => h.candidates.some((c) => repairKey(h.id, c) === tried));
}

/**
 * Whether a saved source ends the repair preview: one on the canvas (`tried`) or on its way (`starting`), even
 * while the check still offers it, since the save may have changed the candidate's code and nothing redraws it.
 */
export function endsOnSave(tried: string | null, starting: string | null): boolean {
  return [tried, starting].some((id) => id !== null && isRepairKey(id));
}

/** The app's counters: each use case run, and each project opened. */
export interface Counters {
  readonly runs: { readonly current: number };
  readonly projects: { readonly current: number };
}

/** Whether a continuation still owns the project, and the canvas. */
export interface Owned {
  readonly project: () => boolean;
  readonly canvas: () => boolean;
}

/** What a continuation begun now still owns when it resumes: the project, until another opens, and the canvas,
 * until another use case runs too. */
export function begun(counters: Counters): Owned {
  const [runAt, projectAt] = [counters.runs.current, counters.projects.current];
  const project = (): boolean => counters.projects.current === projectAt;
  return { project, canvas: () => project() && counters.runs.current === runAt };
}

/** Brings the diagram from before a preview back, only while the continuation owns the canvas. True when Back did (a
 * try started meanwhile makes it do nothing) and the canvas is still owned after it; a Back that fails goes on as long
 * as the canvas is. */
export function restoreIfOwned(mine: Owned, back: () => Promise<boolean>): Promise<boolean> {
  if (!mine.canvas()) return Promise.resolve(false);
  return back().then(
    (ok) => ok && mine.canvas(),
    () => mine.canvas(),
  );
}

/** Asks again and again, taking only the newest answer. One check runs at a time: asks while it runs leave one more to
 * run after it (the newest ask), and the answer of the one that ran is then dropped. Checks parse whole folders, so
 * saves faster than a check must not stack them. */
export interface NewestOnly<T> {
  readonly ask: (ask: () => Promise<T>, take: (t: T) => void, fail: () => void) => void;
  /** Drops every answer still to come, and the ask waiting to run. */
  readonly drop: () => void;
}

interface Ask<T> {
  readonly ask: () => Promise<T>;
  readonly take: (t: T) => void;
  readonly fail: () => void;
}

export function newestOnly<T>(): NewestOnly<T> {
  let asked = 0;
  let running = false;
  let pending: Ask<T> | undefined;
  const run = ({ ask, take, fail }: Ask<T>): void => {
    running = true;
    const mine = asked;
    const settle = (answer: () => void): void => {
      running = false;
      const next = pending;
      pending = undefined;
      if (next) run(next);
      else if (mine === asked) answer();
    };
    let answered: Promise<T>;
    try {
      answered = ask();
    } catch {
      // An ask that throws before its promise fails as a rejected one would, so the next still runs.
      settle(fail);
      return;
    }
    answered.then(
      (t) => {
        settle(() => {
          take(t);
        });
      },
      () => {
        settle(fail);
      },
    );
  };
  return {
    ask: (ask, take, fail): void => {
      asked += 1;
      if (running) pending = { ask, take, fail };
      else run({ ask, take, fail });
    },
    drop: (): void => {
      asked += 1;
      pending = undefined;
    },
  };
}
