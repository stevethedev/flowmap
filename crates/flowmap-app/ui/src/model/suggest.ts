// Find use cases (design: Teaching Flowmap): suggestions grouped by package or folder, ranked
// by what they reach once each has run.
import type { Rank, SuggestedUseCase } from "../types";
import { plural } from "./since";

/** The package the entry is in, else its folder. */
export function groupName(s: SuggestedUseCase): string {
  if (s.package) return s.package;
  const file = s.at.replace(/:\d+$/, "");
  const slash = file.lastIndexOf("/");
  return slash < 0 ? "(top folder)" : file.slice(0, slash);
}

/** A flow this small (a health check) sinks below the rest. */
const SMALL = 3;

/** Below zero when `a` reaches more: more actors first, then more queues, then more lines. */
function byReach(a: Rank, b: Rank): number {
  return b.actors.length - a.actors.length || b.queues - a.queues || b.lines - a.lines;
}

export interface SuggestionGroup {
  readonly name: string;
  readonly rows: readonly SuggestedUseCase[];
}

/** The chosen ids still found and not added since (a reread may have added or dropped one), in the order chosen. */
export function stillChosen(chosen: readonly string[], found: readonly SuggestedUseCase[] | null): string[] {
  return chosen.filter((id) => found?.some((s) => s.id === id && s.added === null) ?? false);
}

/** Groups by name; in each, ranked rows by what they reach, then those not ranked yet, then small flows. */
export function groups(found: readonly SuggestedUseCase[], ranks: ReadonlyMap<string, Rank>): SuggestionGroup[] {
  const tier = (s: SuggestedUseCase): number => {
    const r = ranks.get(s.id);
    if (!r) return 1;
    return r.lines < SMALL ? 2 : 0;
  };
  const by = new Map<string, SuggestedUseCase[]>();
  for (const s of found) by.set(groupName(s), [...(by.get(groupName(s)) ?? []), s]);
  return [...by]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([name, rows]) => ({
      name,
      rows: rows
        .map((s, i) => ({ s, i }))
        .sort((a, b) => {
          const t = tier(a.s) - tier(b.s);
          if (t !== 0) return t;
          const ra = ranks.get(a.s.id);
          const rb = ranks.get(b.s.id);
          const d = ra && rb ? byReach(ra, rb) : 0;
          return d !== 0 ? d : a.i - b.i;
        })
        .map(({ s }) => s),
    }));
}

/** What a suggestion reaches: "Database · OpenAI · 3 queues, 42 lines". */
export function rankLabel(r: Rank): string {
  const others = r.actors.slice(1).filter((a) => !(a === "Queue" && r.queues > 0));
  const size = [r.queues > 0 ? plural(r.queues, "queue", "queues") : "", plural(r.lines, "line", "lines")].filter((x) => x !== "");
  return [...others, size.join(", ")].join(" · ");
}

/** The ranking's status while it runs. */
export function progressLabel(p: { readonly done: number; readonly total: number } | null): string | null {
  if (!p || p.done >= p.total) return null;
  return `Analyzing ${String(p.done)}/${String(p.total)}`;
}
