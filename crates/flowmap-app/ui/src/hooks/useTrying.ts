import { useCallback, useRef, useState } from "react";
import { toggled } from "../model/suggest";
import type { Shown, View } from "../types";

/** What trying a suggestion needs from the backend. */
export interface TryApi {
  readonly trySuggestion: (id: string, open: readonly string[]) => Promise<Shown>;
  readonly stopTrying: () => Promise<null>;
}

export interface Trying {
  /** The suggestion on the canvas, by id, while one is tried. */
  readonly tried: string | null;
  /** Shows a suggestion's diagram; null, or why it could not run. */
  readonly start: (id: string) => Promise<string | null>;
  readonly toggle: (id: string, opening: boolean) => Promise<void>;
  /** Puts back the diagram from before the first try. */
  readonly back: () => Promise<void>;
  /** Lets the try go without redrawing: something else has taken the canvas. */
  readonly drop: () => void;
}

/**
 * Trying a suggested use case before adding it (design: Teaching Flowmap): its diagram takes
 * the canvas, a throwaway Tier 1 run the backend keeps while it is tried, and Back puts the
 * diagram from before back.
 */
export function useTrying(
  api: TryApi,
  { view, open, show }: { view: View | null; open: readonly string[]; show: (v: View, o: readonly string[]) => Promise<void> },
): Trying {
  const [tried, setTried] = useState<string | null>(null);
  const latest = useRef({ view, open, tried });
  latest.current = { view, open, tried };
  const before = useRef<{ view: View; open: readonly string[] } | null>(null);

  const start = useCallback(
    async (id: string): Promise<string | null> => {
      const { view: v, open: o, tried: t } = latest.current;
      try {
        const s = await api.trySuggestion(id, []);
        if (t === null) before.current = v ? { view: v, open: o } : null;
        await show(s.view, s.open);
        setTried(id);
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [api, show],
  );

  const toggle = useCallback(
    async (id: string, opening: boolean): Promise<void> => {
      const { open: o, tried: t } = latest.current;
      if (t === null) return;
      const s = await api.trySuggestion(t, toggled(o, id, opening));
      await show(s.view, s.open);
    },
    [api, show],
  );

  const back = useCallback(async (): Promise<void> => {
    if (latest.current.tried === null) return;
    setTried(null);
    await api.stopTrying();
    const b = before.current;
    before.current = null;
    if (b) await show(b.view, b.open);
  }, [api, show]);

  const drop = useCallback((): void => {
    setTried(null);
    before.current = null;
  }, []);

  return { tried, start, toggle, back, drop };
}
