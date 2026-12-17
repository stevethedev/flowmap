import { useCallback, useRef, useState } from "react";
import type { Selection } from "../model/selection";
import type { Shown, Toggle, View } from "../types";

/** What trying a suggestion needs from the backend. */
export interface TryApi {
  readonly trySuggestion: (id: string, open: readonly string[], toggle: Toggle | null) => Promise<Shown>;
  readonly stopTrying: () => Promise<null>;
}

/** What a drop gives back for the redraw: the boxes open and the selection from before the try. */
export type Dropped = { readonly open: readonly string[]; readonly sel: Selection } | null;

export interface Trying {
  /** The suggestion on the canvas, by id, while one is tried. */
  readonly tried: string | null;
  /** Shows a suggestion's diagram; null, or why it could not run. */
  readonly start: (id: string) => Promise<string | null>;
  readonly toggle: (id: string, opening: boolean) => Promise<void>;
  /**
   * Puts back the diagram from before the first try, or an empty canvas when there was none.
   * False when a newer try or a drop took the canvas meanwhile: the caller's next step is stale.
   */
  readonly back: () => Promise<boolean>;
  /**
   * Lets the try go without redrawing: something else has taken the canvas. Null when nothing was
   * tried, else the boxes open and the selection before the try (none when nothing was shown), for the redraw.
   */
  readonly drop: () => Dropped;
  /**
   * Whether a try holds the canvas: from the moment it starts (before `tried` is set) until Back or
   * a drop. The saved use case's boxes do not open meanwhile, and its layouts in flight are dropped.
   */
  readonly owns: () => boolean;
}

/**
 * Trying a suggested use case before adding it (design: Teaching Flowmap): its diagram takes
 * the canvas, a throwaway Tier 1 run the backend keeps while it is tried, and Back puts the
 * diagram from before back (`clear` empties the canvas when there was none) with its selection.
 *
 * Every try, toggle, Back and drop takes a number; an answer that comes back after a newer one
 * was asked for is not shown. `show` lays out first and sets nothing once `isCurrent` says no.
 */
export function useTrying(
  api: TryApi,
  {
    view,
    open,
    sel,
    select,
    show,
    clear,
  }: {
    view: View | null;
    open: readonly string[];
    sel: Selection;
    select: (s: Selection) => void;
    show: (v: View, o: readonly string[], isCurrent: () => boolean) => Promise<void>;
    clear: () => void;
  },
): Trying {
  const [tried, setTried] = useState<string | null>(null);
  const latest = useRef({ view, open, sel, tried });
  latest.current = { view, open, sel, tried };
  const before = useRef<{ view: View; open: readonly string[]; sel: Selection } | null>(null);
  const seq = useRef(0);
  // The number of the last try started, and of the last Back or drop.
  const lastStart = useRef(0);
  const lastStop = useRef(0);
  // The try being started, until it is shown or given up: no box opens in the one before meanwhile.
  const starting = useRef<number | null>(null);
  // `tried`, kept ahead of renders: Back, a drop or a try in the same tick as the last one see it.
  const held = useRef(false);
  // The last let-go sent to the backend: a try waits for it, or it would let the new try go.
  const stopping = useRef<Promise<unknown> | null>(null);
  const stop = useCallback((): Promise<null> => {
    const s = api.stopTrying();
    const settled = s.then(
      () => null,
      () => null,
    );
    stopping.current = settled;
    void settled.then(() => {
      if (stopping.current === settled) stopping.current = null;
    });
    return s;
  }, [api]);

  const back = useCallback(async (): Promise<boolean> => {
    const n = ++seq.current;
    lastStop.current = n;
    starting.current = null;
    if (!held.current) return true;
    try {
      await stop();
    } catch {
      // The tried copy is throwaway: the diagram goes back whether or not the backend let it go.
    }
    const current = (): boolean => n === seq.current;
    // A try started meanwhile takes the canvas, and keeps the diagram from before for its own Back;
    // a drop meanwhile gave the canvas to something else, which must not be cleared.
    if (!current()) return false;
    const b = before.current;
    // Still tried until the diagram from before is back, so the try on screen is never saved.
    try {
      if (b) {
        await show(b.view, b.open, current);
        if (current()) select(b.sel);
      } else clear();
    } catch (e) {
      // The diagram from before did not draw: the try must not stay on screen as the use case.
      if (current()) clear();
      throw e;
    } finally {
      if (current()) {
        before.current = null;
        held.current = false;
        setTried(null);
      }
    }
    return current();
  }, [stop, show, clear, select]);

  const start = useCallback(
    async (id: string): Promise<string | null> => {
      const n = ++seq.current;
      lastStart.current = n;
      starting.current = n;
      const current = (): boolean => n === seq.current;
      // Let go after it was asked for, with no try since: the backend's copy goes too.
      const superseded = (): null => {
        if (lastStop.current > n && lastStart.current === n) void stop();
        return null;
      };
      try {
        const pending = stopping.current;
        if (pending) {
          await pending;
          if (!current()) return null;
        }
        const s = await api.trySuggestion(id, [], null);
        if (!current()) return superseded();
        const { view: v, open: o, sel: was } = latest.current;
        // The diagram from before the first try, kept only once this try is on screen.
        const first = !held.current;
        const kept = v ? { view: v, open: o, sel: was } : null;
        await show(s.view, s.open, current);
        if (!current()) return superseded();
        if (first) before.current = kept;
        // The try's diagram holds neither the saved use case's items nor an earlier try's; Back puts the first back.
        select(null);
        held.current = true;
        setTried(id);
        return null;
      } catch (e) {
        if (!current()) return null;
        // The backend may hold this try already: with none shown it goes, else the preview ends.
        if (held.current) void back().catch(() => false);
        else void stop().catch(() => null);
        return String(e);
      } finally {
        if (starting.current === n) starting.current = null;
      }
    },
    [api, show, stop, back, select],
  );

  const toggle = useCallback(
    async (id: string, opening: boolean): Promise<void> => {
      // The rendered try, not `held`: its open boxes come with the same render.
      const { open: o, tried: t } = latest.current;
      // Nothing tried, Back on its way, or a newer try coming: no box opens in the try.
      if (t === null || lastStop.current > lastStart.current || starting.current !== null) return;
      const n = ++seq.current;
      const current = (): boolean => n === seq.current;
      const s = await api.trySuggestion(t, o, { id, opening });
      if (current()) await show(s.view, s.open, current);
      // Let go after it was asked for, with no try since: the backend's copy goes too.
      else if (lastStop.current > n && lastStart.current < n) void stop();
    },
    [api, show, stop],
  );

  const drop = useCallback((): Dropped => {
    const n = ++seq.current;
    lastStop.current = n;
    const kept = before.current;
    before.current = null;
    starting.current = null;
    if (!held.current) return null;
    held.current = false;
    setTried(null);
    void stop().catch(() => null);
    return { open: kept?.open ?? [], sel: kept?.sel ?? null };
  }, [stop]);

  const owns = useCallback((): boolean => starting.current !== null || held.current, []);

  return { tried, start, toggle, back, drop, owns };
}
