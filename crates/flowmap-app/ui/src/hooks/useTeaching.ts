import { useCallback, useEffect, useRef, useState } from "react";
import { sinceOf, type Since } from "../model/since";
import type { CatalogRow, Key, Preview, UnknownCall, View } from "../types";

/** What teaching needs from the backend. */
export interface TeachApi {
  readonly unknownCalls: () => Promise<UnknownCall[]>;
  readonly previewEntry: (toml: string, site: string, origin: Key, open: readonly string[]) => Promise<Preview>;
  readonly saveEntry: (toml: string, site: string) => Promise<null>;
  readonly replaceEntry: (kind: string, index: number, expect: Key, toml: string, site: string) => Promise<null>;
}

export interface Teaching {
  /** The use case's calls Flowmap cannot see into, once read. */
  readonly unknown: readonly UnknownCall[] | null;
  /** The call being taught, if one is. */
  readonly teaching: UnknownCall | null;
  /** The catalog entry being edited, when Teach was opened from the catalog rather than a call. */
  readonly editing: CatalogRow | null;
  readonly start: (call: UnknownCall, editing?: CatalogRow) => void;
  readonly stop: () => Promise<void>;
  /** Lets go of the call and its preview without redrawing: the diagram under it is going away. */
  readonly reset: () => void;
  /** Whether the canvas shows a preview rather than the analysis. */
  readonly previewing: boolean;
  /** The preview's marks against the diagram without the entry. */
  readonly since: Since | null;
  /** The preview, why there is none, or null when it was let go before it landed. */
  readonly preview: (toml: string) => Promise<Preview | string | null>;
  readonly back: () => Promise<void>;
  /** Lets the preview go without redrawing: a re-analysis has put the diagram back already. */
  readonly drop: () => void;
  readonly save: (toml: string) => Promise<string | null>;
}

/** What the preview is marked against, in the words a line's tooltip uses. */
const WITHOUT = { short: "without the entry", title: "The diagram before this entry" };

/**
 * Teaching Flowmap a call (design: Teaching Flowmap): the preview takes the canvas, marked
 * as Compare marks a commit, and Back puts the diagram back. A save re-runs the analysis,
 * whose update redraws, so the preview is simply let go.
 */
export function useTeaching(
  api: TeachApi,
  {
    view,
    open,
    show,
    enabled,
    scope,
  }: {
    view: View | null;
    open: readonly string[];
    show: (v: View, o: readonly string[]) => Promise<void>;
    enabled: boolean;
    /** The use case on screen: another one lets go of the call and its preview. */
    scope: string;
  },
): Teaching {
  const [unknown, setUnknown] = useState<readonly UnknownCall[] | null>(null);
  const [teaching, setTeaching] = useState<UnknownCall | null>(null);
  const [editing, setEditing] = useState<CatalogRow | null>(null);
  const [shown, setShown] = useState<{ since: Since; before: { view: View; open: readonly string[] } } | null>(null);
  const previewing = shown !== null;
  const latest = useRef({ view, open, shown });
  latest.current = { view, open, shown };
  // Bumped whenever what a pending preview was asked for is let go: one that lands after shows nothing.
  const request = useRef(0);
  // A preview being drawn, and the diagram it covers: Back pressed meanwhile puts that back once it is drawn.
  // Whatever else lets it go (an update, another use case) has drawn the diagram already.
  const drawing = useRef<{ drawn: Promise<void>; before: { view: View; open: readonly string[] } } | null>(null);

  const forget = useCallback((): void => {
    request.current += 1;
    drawing.current = null;
    setTeaching(null);
    setEditing(null);
    setShown(null);
  }, []);

  useEffect(forget, [scope, forget]);

  // The analysis went away (another project): the call and its preview go with it.
  const analyzed = view !== null;
  useEffect(() => {
    if (!analyzed) forget();
  }, [analyzed, forget]);

  useEffect(() => {
    if (!enabled || !view) {
      setUnknown(null);
      return;
    }
    if (latest.current.shown) return;
    let live = true;
    api.unknownCalls().then(
      (u) => {
        if (live) setUnknown(u);
      },
      () => {
        if (live) setUnknown(null);
      },
    );
    return (): void => {
      live = false;
    };
  }, [api, view, enabled]);

  const back = useCallback(async (): Promise<void> => {
    // A preview still pending is let go too: it would show what Back took away.
    request.current += 1;
    const s = latest.current.shown;
    if (s) {
      setShown(null);
      await show(s.before.view, s.before.open);
      return;
    }
    const d = drawing.current;
    if (!d) return;
    drawing.current = null;
    try {
      await d.drawn;
    } finally {
      await show(d.before.view, d.before.open);
    }
  }, [show]);

  const preview = useCallback(
    async (toml: string): Promise<Preview | string | null> => {
      if (!teaching) return "Pick a call to teach first.";
      const origin = teaching.keys.at(0);
      if (!origin) return "This call has no name Flowmap can look up.";
      const { view: v, open: o, shown: s } = latest.current;
      const before = s?.before ?? (v ? { view: v, open: o } : null);
      if (!before) return "Nothing is analyzed.";
      request.current += 1;
      const asked = request.current;
      try {
        const p = await api.previewEntry(toml, teaching.site, origin, before.open);
        if (asked !== request.current) return null;
        const mine = { drawn: show(p.view, before.open), before };
        drawing.current = mine;
        try {
          await mine.drawn;
        } finally {
          if (drawing.current === mine) drawing.current = null;
        }
        if (asked !== request.current) return null;
        setShown({ since: sinceOf(WITHOUT, p.comparison), before });
        return p;
      } catch (e) {
        return asked === request.current ? String(e) : null;
      }
    },
    [api, show, teaching],
  );

  const save = useCallback(
    async (toml: string): Promise<string | null> => {
      if (!teaching) return "Pick a call to teach first.";
      try {
        if (editing) {
          const expect = { module: editing.module, function: editing.function };
          await api.replaceEntry(editing.kind, editing.index, expect, toml, teaching.site);
        } else {
          await api.saveEntry(toml, teaching.site);
        }
        forget();
        return null;
      } catch (e) {
        return String(e);
      }
    },
    [api, teaching, editing, forget],
  );

  const drop = useCallback((): void => {
    request.current += 1;
    drawing.current = null;
    setShown(null);
  }, []);

  const start = useCallback((call: UnknownCall, row?: CatalogRow): void => {
    request.current += 1;
    setTeaching(call);
    setEditing(row ?? null);
  }, []);
  const stop = useCallback(async (): Promise<void> => {
    request.current += 1;
    setTeaching(null);
    setEditing(null);
    await back();
  }, [back]);

  return { unknown, teaching, editing, start, stop, reset: forget, previewing, since: shown?.since ?? null, preview, back, drop, save };
}
