import { useEffect, useState } from "react";
import type { Rank, Ranked } from "../types";

/** What ranking needs from the backend. */
export interface RankApi {
  readonly rankSuggestions: (onRank: (r: Ranked) => void) => Promise<null>;
  readonly stopRanking: () => Promise<null>;
}

export interface Ranking {
  /** Each suggestion's reach once it has run, by id. */
  readonly ranks: ReadonlyMap<string, Rank>;
  readonly progress: { readonly done: number; readonly total: number } | null;
}

/**
 * Ranks the suggestions found (design: Teaching Flowmap): each runs in the background and its
 * reach streams in. The ranking stops when the panel closes or the suggestions are read again.
 */
export function useRanking(api: RankApi, found: readonly unknown[] | null, active: boolean): Ranking {
  const [ranks, setRanks] = useState<ReadonlyMap<string, Rank>>(new Map());
  const [progress, setProgress] = useState<Ranking["progress"]>(null);
  useEffect(() => {
    if (!active || !found || found.length === 0) return;
    setRanks(new Map());
    setProgress({ done: 0, total: found.length });
    let live = true;
    api
      .rankSuggestions((r) => {
        if (!live) return;
        // Results come from several threads: the count never goes back.
        setProgress((p) => ({ done: Math.max(r.done, p?.done ?? 0), total: r.total }));
        const rank = r.rank;
        if (rank) setRanks((m) => new Map(m).set(r.id, rank));
      })
      .catch(() => {
        if (live) setProgress(null);
      });
    return (): void => {
      live = false;
      void api.stopRanking();
    };
  }, [api, found, active]);
  return { ranks, progress };
}
