import { useCallback, useRef, useState } from "react";
import type { Shown, Toggle, View } from "../types";

/** What trying a suggestion needs from the backend. */
export interface TryApi {
  readonly trySuggestion: (id: string, open: readonly string[], toggle: Toggle | null) => Promise<Shown>;
  readonly stopTrying: () => Promise<null>;
}

export interface Trying {
  /** The suggestion on the canvas, by id, while one is tried. */
  readonly tried: string | null;
  /** Shows a suggestion's diagram; null, or why it could not run. */
  readonly start: (id: string) => Promise<string | null>;
  readonly toggle: (id: string, opening: boolean) => Promise<void>;
  /** Puts back the diagram from before the first try, or an empty canvas when there was none. */
  readonly back: () => Promise<void>;
  /** Lets the try go without redrawing: something else has taken the canvas. Whether one was tried. */
  readonly drop: () => boolean;
}

/**
 * Trying a suggested use case before adding it (design: Teaching Flowmap): its diagram takes
 * the canvas, a throwaway Tier 1 run the backend keeps while it is tried, and Back puts the
 * diagram from before back (`clear` empties the canvas when there was none).
 *
 * Every try, toggle, Back and drop takes a number; an answer that comes back after a newer one
 * was asked for is not shown. `show` lays out first and sets nothing once `isCurrent` says no.
 */
export function useTrying(
  api: TryApi,
  {
    view,
    open,
    show,
    clear,
  }: {
    view: View | null;
    open: readonly string[];
    show: (v: View, o: readonly string[], isCurrent: () => boolean) => Promise<void>;
    clear: () => void;
  },
): Trying {
  const [tried, setTried] = useState<string | null>(null);
  const latest = useRef({ view, open, tried });
  latest.current = { view, open, tried };
  const before = useRef<{ view: View; open: readonly string[] } | null>(null);
  const seq = useRef(0);
  // The number of the last try started, and of the last Back or drop.
  const lastStart = useRef(0);
  const lastStop = useRef(0);

  const start = useCallback(
    async (id: string): Promise<string | null> => {
      const n = ++seq.current;
      lastStart.current = n;
      const current = (): boolean => n === seq.current;
      // Let go after it was asked for, with no try since: the backend's copy goes too.
      const superseded = (): null => {
        if (lastStop.current > n && lastStart.current === n) void api.stopTrying();
        return null;
      };
      try {
        const s = await api.trySuggestion(id, [], null);
        if (!current()) return superseded();
        const { view: v, open: o, tried: t } = latest.current;
        // The diagram from before the first try, kept only once this try is on screen.
        const kept = t === null ? (v ? { view: v, open: o } : null) : before.current;
        await show(s.view, s.open, current);
        if (!current()) return superseded();
        before.current = kept;
        setTried(id);
        return null;
      } catch (e) {
        return current() ? String(e) : null;
      }
    },
    [api, show],
  );

  const toggle = useCallback(
    async (id: string, opening: boolean): Promise<void> => {
      const { open: o, tried: t } = latest.current;
      // Nothing tried, or Back on its way: no box opens in the try.
      if (t === null || lastStop.current > lastStart.current) return;
      const n = ++seq.current;
      const current = (): boolean => n === seq.current;
      const s = await api.trySuggestion(t, o, { id, opening });
      if (current()) await show(s.view, s.open, current);
      // Let go after it was asked for, with no try since: the backend's copy goes too.
      else if (lastStop.current > n && lastStart.current < n) void api.stopTrying();
    },
    [api, show],
  );

  const back = useCallback(async (): Promise<void> => {
    const n = ++seq.current;
    lastStop.current = n;
    if (latest.current.tried === null) return;
    try {
      await api.stopTrying();
    } catch {
      // The tried copy is throwaway: the diagram goes back whether or not the backend let it go.
    }
    // A try started meanwhile takes the canvas, and keeps the diagram from before for its own Back.
    if (lastStart.current > n) return;
    const b = before.current;
    const current = (): boolean => n === seq.current;
    // Still tried until the diagram from before is back, so the try on screen is never saved. A try
    // started meanwhile keeps the diagram from before for its own Back.
    try {
      if (b) await show(b.view, b.open, current);
      else clear();
    } finally {
      if (current()) {
        before.current = null;
        setTried(null);
      }
    }
  }, [api, show, clear]);

  const drop = useCallback((): boolean => {
    const n = ++seq.current;
    lastStop.current = n;
    before.current = null;
    if (latest.current.tried === null) return false;
    setTried(null);
    void api.stopTrying();
    return true;
  }, [api]);

  return { tried, start, toggle, back, drop };
}
